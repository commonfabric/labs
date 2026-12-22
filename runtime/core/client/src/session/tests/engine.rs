//! A signed loopback engine multiplexes browser mounts, projected rows and verb calls.

use super::*;
use crate::{Entity, Read, at};
use commonfabric_core_protocol::protocol::{
    Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage, Outcome, RefusalMessage,
    StreamMessage, SubscriptionDelta,
};
use commonfabric_core_protocol::wire::Writer;

async fn baseline(
    client: &Client,
    peer: &mut Socket,
    plan: u8,
) -> Result<(EngineStream, EngineMount)> {
    let mut stream = client.engine_deliveries()?;
    assert!(client.engine_deliveries().is_err());
    let target = at(&client.home_address()?, Entity::Row([6; 32]), vec![])?;
    let respond = async {
        let space = client.principal().digest();
        describe_target(peer, space).await?;
        let (ClientMessage::Subscribe(request), opts) =
            ClientMessage::decode_read(&binary(peer).await?)?
        else {
            panic!("Expected a UI subscription")
        };
        assert!(!opts.rows);
        assert!(!request.include_changes);
        assert_eq!(request.view, 19);
        let mut w = Writer::payload();
        w.len(32).unwrap();
        w.bytes(&[8; 32]).unwrap();
        w.text(
            &client
                .principal()
                .as_str()
                .encode_utf16()
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for bytes in [&space, &[6; 32]] {
            w.len(bytes.len()).unwrap();
            w.bytes(bytes).unwrap();
        }
        w.bytes(&[plan; 32]).unwrap();
        w.u32(request.view).unwrap();
        let first = ServerMessage::First(FirstMessage {
            seq: 3,
            sub_id: request.sub_id,
            request_id: request.request_id,
            positions: Default::default(),
            dictionaries: Dictionaries {
                identifiers: w.finish(),
                ..Default::default()
            },
            rows: vec![],
            support_rows: vec![],
            changes: None,
        });
        send(peer, 0, first.encode()?).await
    };
    let receive = async {
        let mount = client.mount_view(&target, Read::default()).await?;
        let delivery = stream.next().await?;
        assert_eq!(delivery.wire_seq, 3);
        match ServerMessage::decode(&delivery.bytes)? {
            ServerMessage::First(m) if plan == 5 => assert_eq!((m.seq, m.sub_id), (1, mount.id())),
            ServerMessage::Refusal(m) if plan != 5 => {
                assert_eq!((m.seq, m.sub_id), (1, mount.id()))
            }
            _ => panic!("Wrong baseline for pinned mount"),
        }
        Ok(mount)
    };
    let ((), mount) = tokio::try_join!(respond, receive)?;
    Ok((stream, mount))
}

fn gesture(client: &Client, sub: u32) -> Result<Vec<u8>> {
    let mut id = vec![8; 32];
    id.extend(1u32.to_le_bytes());
    id.extend((sub - 1).to_le_bytes());
    Ok(ClientMessage::Event(EventMessage {
        client_event_id: id,
        space: client.principal().digest().to_vec(),
        instance: vec![6; 32],
        plan: Some([5; 32]),
        handler: 18,
        created_at_ms: crate::now() as f64,
        owning_row: None,
        arguments: vec![0; 4],
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
    })
    .encode()?)
}

#[tokio::test]
async fn one_engine_receives_a_mixed_frame_once_and_stops_on_disconnect() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (mut stream, mount) = baseline(&client, &mut peer, 5).await?;
    let id = mount.id();
    let target = at(
        &client.home_address()?,
        Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let respond = async {
        let (ClientMessage::Subscribe(query), opts) =
            ClientMessage::decode_read(&binary(&mut peer).await?)?
        else {
            panic!("Expected a projected subscription")
        };
        assert!(opts.rows);
        assert_ne!(query.sub_id, id);
        let first = ServerMessage::First(FirstMessage {
            seq: 4,
            sub_id: query.sub_id,
            request_id: query.request_id,
            positions: Default::default(),
            dictionaries: Default::default(),
            rows: vec![0; 8],
            support_rows: vec![],
            changes: None,
        });
        send(&mut peer, 0, first.encode()?).await?;
        let signed = interaction::Signed::decode(&binary(&mut peer).await?).unwrap();
        let interaction::Body::Invoke(call) = signed.body else {
            panic!("Expected invocation")
        };
        let interaction::Action::Event(event) = call.action else {
            panic!("Expected event")
        };
        assert_eq!(event.authority, interaction::Authority::Ordinary);
        let frame = FrameMessage {
            seq: 5,
            deltas: [id, query.sub_id]
                .map(|sub_id| SubscriptionDelta {
                    sub_id,
                    request_id: None,
                    positions: Default::default(),
                    delta: vec![],
                })
                .to_vec(),
            replies: vec![EventOutcome {
                client_event_id: call.client_event_id,
                kind: Outcome::Busy { retry_after_ms: 7 },
            }],
            ..Default::default()
        };
        send(&mut peer, 0, ServerMessage::Frame(frame).encode()?).await?;
        let stream = ServerMessage::Stream(StreamMessage {
            seq: 6,
            sub_id: id,
            hole: vec![],
            text: vec![],
        });
        send(&mut peer, 0, stream.encode()?).await?;
        let ClientMessage::Unsubscribe(ended) = ClientMessage::decode(&binary(&mut peer).await?)?
        else {
            panic!("Expected unsubscribe")
        };
        assert_eq!(ended.sub_id, id);
        let refused = ServerMessage::Refusal(RefusalMessage {
            seq: 7,
            sub_id: id,
            request_id: id,
            reason: Refusal::Refused,
        });
        send(&mut peer, 0, refused.encode()?).await?;
        drop(peer);
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    };
    let receive = async {
        let mut rows = client
            .open_read(&target, [6; 32], 17, Read::default(), false)
            .await?;
        assert!(!rows.next().await?.delta);
        let wrong = gesture(&client, id + 1)?;
        assert!(client.submit_fixture(&mount, &wrong).await.is_err());
        let event = gesture(&client, id)?;
        let ClientMessage::Event(mut child) = ClientMessage::decode(&event)? else {
            panic!("Expected a gesture")
        };
        child.instance = vec![7; 32];
        let child = ClientMessage::Event(child).encode()?;
        assert!(client.submit_fixture(&mount, &child).await.is_err());
        let reply = client.submit_fixture(&mount, &event).await?;
        assert_eq!(reply.json["status"], "busy");
        let delivery = stream.next().await?;
        let ServerMessage::Frame(frame) = ServerMessage::decode(&delivery.bytes)? else {
            panic!("Expected a mixed frame")
        };
        assert_eq!((delivery.wire_seq, frame.seq), (5, 2));
        assert_eq!(frame.deltas.len(), 1);
        assert_eq!(frame.deltas[0].sub_id, id);
        assert_eq!(frame.replies.len(), 1);
        assert!(rows.next().await?.delta);
        let ServerMessage::Stream(update) = ServerMessage::decode(&stream.next().await?.bytes)?
        else {
            panic!("Expected a stream")
        };
        assert_eq!(update.seq, 3);
        mount.unmount().await?;
        assert!(stream.next().await.err().unwrap().is_unreachable());
        Ok(())
    };
    tokio::try_join!(respond, receive)?;
    Ok(())
}

#[tokio::test]
async fn simultaneous_gestures_on_one_mount_settle_in_input_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (_stream, mount) = baseline(&client, &mut peer, 5).await?;
    let first = gesture(&client, mount.id())?;
    let ClientMessage::Event(mut next) = ClientMessage::decode(&first)? else {
        panic!("Expected a gesture")
    };
    let first_id = commonfabric_core_identity::sha256(&next.client_event_id);
    next.client_event_id[32..36].copy_from_slice(&2u32.to_le_bytes());
    let second = ClientMessage::Event(next).encode()?;
    let mut another = client.clone();
    let respond = async {
        for n in 1..=2u32 {
            let signed = interaction::Signed::decode(&binary(&mut peer).await?).unwrap();
            let interaction::Body::Invoke(call) = signed.body else {
                panic!("Expected invocation")
            };
            assert_eq!(call.client_event_id[32..36], n.to_le_bytes());
            let frame = FrameMessage {
                seq: 3 + u64::from(n),
                replies: vec![EventOutcome {
                    client_event_id: call.client_event_id,
                    kind: Outcome::Busy { retry_after_ms: n },
                }],
                ..Default::default()
            };
            send(&mut peer, 0, ServerMessage::Frame(frame).encode()?).await?;
        }
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    };
    let (first, second, ()) = tokio::try_join!(
        biased;
        client.submit_fixture(&mount, &first),
        another.submit_fixture(&mount, &second),
        respond,
    )?;
    assert_eq!(first.json["status"], "busy");
    assert_eq!(second.json["status"], "busy");
    assert!(client.busy.lock().unwrap().is_empty());
    let mut outage = client.outage(crate::retry::BusyKind::Write);
    let query = ClientError::Busy {
        message: "Outcome unavailable".into(),
        retry_after_ms: Some(1),
    };
    let result = timeout(
        TIMEOUT,
        client.settle_busy(&mut outage, first_id, Err(query.into())),
    )
    .await?;
    assert!(
        matches!(result, Err(error) if error.downcast_ref::<ClientError>().is_some_and(ClientError::is_busy))
    );
    assert!(client.busy.lock().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_mismatched_plan_does_not_activate_the_mount() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (_stream, mount) = baseline(&client, &mut peer, 7).await?;
    let event = gesture(&client, mount.id())?;
    assert!(client.submit_fixture(&mount, &event).await.is_err());
    Ok(())
}

#[tokio::test]
async fn an_engine_signs_export_authority_for_ordinary_verbs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let target = at(
        &client.home_address()?,
        Entity::Row([6; 32]),
        vec!["reset".into()],
    )?;
    let space = client.principal().digest();
    let respond = async {
        describe_target(&mut peer, space).await?;
        let signed = interaction::Signed::decode(&binary(&mut peer).await?).unwrap();
        let interaction::Body::Invoke(call) = signed.body else {
            panic!("Expected invocation")
        };
        let interaction::Action::Event(event) = call.action else {
            panic!("Expected event")
        };
        assert_eq!(event.target.handler, 18);
        assert_eq!(event.authority, interaction::Authority::Export);
        drop(peer);
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    };
    let call = async {
        assert!(
            client
                .call(&target, json!({}), [7; 32], &mut |_| Ok(false))
                .await
                .is_err()
        );
        Ok(())
    };
    tokio::try_join!(respond, call)?;
    Ok(())
}

#[tokio::test]
async fn delivery_loss_retires_paints_without_closing_the_row_lease() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (mut stream, mount) = baseline(&client, &mut peer, 5).await?;
    let event = gesture(&client, mount.id())?;
    let mut seq = 3;
    for _ in 0..33 {
        let m = ServerMessage::Stream(StreamMessage {
            seq: seq + 1,
            sub_id: mount.id(),
            hole: vec![],
            text: vec![],
        });
        client.routes.dispatch(m.encode()?.into(), &mut seq)?;
    }
    assert!(matches!(stream.next().await, Err(ClientError::Protocol(_))));
    assert!(client.submit_fixture(&mount, &event).await.is_err());
    assert!(client.is_connected());
    Ok(())
}

#[tokio::test]
async fn dropping_the_engine_inbox_retires_its_gestures() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (stream, mount) = baseline(&client, &mut peer, 5).await?;
    let event = gesture(&client, mount.id())?;
    drop(stream);
    assert!(client.submit_fixture(&mount, &event).await.is_err());
    assert!(client.is_connected());
    Ok(())
}

#[tokio::test]
async fn a_later_withdrawal_does_not_hide_a_queued_gesture_receipt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let (mut stream, mount) = baseline(&client, &mut peer, 5).await?;
    let id = mount.id();
    let ClientMessage::Event(event) = ClientMessage::decode(&gesture(&client, id)?)? else {
        panic!("Expected a gesture")
    };
    let mut seq = 3;
    for m in [
        ServerMessage::Frame(FrameMessage {
            seq: 4,
            outcomes: vec![EventOutcome {
                client_event_id: event.client_event_id.clone(),
                kind: Outcome::Committed {
                    allocations: vec![],
                },
            }],
            ..Default::default()
        }),
        ServerMessage::Refusal(RefusalMessage {
            seq: 5,
            sub_id: id,
            request_id: id,
            reason: Refusal::Refused,
        }),
    ] {
        client.routes.dispatch(m.encode()?.into(), &mut seq)?;
    }
    assert!(client.check_gesture(&event).is_err());
    let receipt = stream.next().await?;
    assert_eq!(receipt.wire_seq, 4);
    let ServerMessage::Frame(frame) = ServerMessage::decode(&receipt.bytes)? else {
        panic!("Missing settlement")
    };
    assert_eq!(frame.outcomes[0].client_event_id, event.client_event_id);
    assert_eq!(stream.next().await?.wire_seq, 5);
    Ok(())
}

#[tokio::test]
async fn a_read_with_named_arguments_rejects_a_different_export_binding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let target = at(
        &client.home_address()?,
        Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let space = client.principal().digest();
    let respond = async {
        describe_target(&mut peer, space).await?;
        let (ClientMessage::Subscribe(request), opts) =
            ClientMessage::decode_read(&binary(&mut peer).await?)?
        else {
            panic!("Expected a query")
        };
        assert!(opts.once && opts.rows);
        let mut ids = Writer::payload();
        ids.u32(request.sub_id).unwrap();
        ids.bytes(&[6; 32]).unwrap();
        ids.bytes(&[5; 32]).unwrap();
        ids.u32(request.view + 1).unwrap();
        ids.byte(1).unwrap();
        let first = ServerMessage::First(FirstMessage {
            seq: 3,
            sub_id: request.sub_id,
            request_id: request.request_id,
            positions: Default::default(),
            dictionaries: Dictionaries {
                identifiers: ids.finish(),
                ..Default::default()
            },
            rows: vec![0; 8],
            support_rows: vec![],
            changes: None,
        });
        send(&mut peer, 0, first.encode()?).await
    };
    let receive = async {
        let mut rows = client
            .read_export(&target, &json!({}), Read::default(), true)
            .await?;
        let error = rows.labeled().await.unwrap_err();
        assert!(matches!(
            error.downcast_ref(),
            Some(ClientError::Protocol(_))
        ));
        Ok(())
    };
    tokio::try_join!(respond, receive)?;
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn output_retention_needs_an_offer_and_stops_on_lost_authority_or_features() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut person = credentials(1);
    person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
    let open = || crate::Replica::open(dir.path(), &person, None, [4; 32], 1024);
    for reason in ["features", "authority"] {
        let (mut client, _peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
        client.credentials = Arc::new(credentials(1));
        let r = open()?;
        assert!(client.attach_replica(r.clone()).is_err());
        let mut pinned = credentials(1);
        pinned.deployment = person.deployment.clone();
        client.credentials = Arc::new(pinned);
        assert!(!client.attach_replica(r.clone())?);
        assert!(r.is_invalid());
        r.erase()?;
        client.retention_ms = Some(60000);
        let active = open()?;
        assert!(client.attach_replica(active.clone())?);
        let failure = crate::Failure(serde_json::json!({"reason":reason}));
        client.routes.close(Some(&failure));
        assert!(active.is_invalid());
        active.invalidated().await;
        active.erase()?;
    }
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn a_busy_replica_cannot_attach_after_the_first_online_mount() -> Result<()> {
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let mut person = credentials(1);
    person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
    client.credentials = Arc::new(person);
    client.retention_ms = Some(60000);
    let replica = crate::Replica::open(dir.path(), &client.credentials, None, [4; 32], 1024)?;
    let busy = replica.clone();
    let (ready, started) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let _lock = busy.database().unwrap();
        ready.send(()).unwrap();
        let _ = wait.recv_timeout(Duration::from_secs(10));
    });
    started.await?;
    // Dropping this separate runtime joins its blocking validator. The
    // signed session stays open on the test runtime for the last check.
    let (sent, outcome) = tokio::sync::oneshot::channel();
    let candidate = replica.clone();
    let reader = client.clone();
    let validation = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let attached = runtime
            .block_on(reader.attach_replica_with_timeout(candidate, Duration::from_millis(25)));
        let _ = sent.send(attached);
    });
    let online = async {
        assert!(!outcome.await??);
        assert!(replica.locally_retired());
        assert!(client.output_replica().is_none());
        baseline(&client, &mut peer, 5).await
    };
    let result = tokio::time::timeout(Duration::from_secs(3), online).await;
    let _ = release.send(());
    writer.join().unwrap();
    validation.join().unwrap();
    let (_stream, _mount) = result??;
    assert!(replica.is_invalid());
    assert!(client.output_replica().is_none());
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn stalled_inbox_still_processes_a_later_withdrawal() -> Result<()> {
    check_inbox_withdrawal(false).await
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn a_delayed_binding_error_does_not_repeat_the_frame_withdrawal() -> Result<()> {
    check_inbox_withdrawal(true).await
}

#[cfg(feature = "replica")]
async fn check_inbox_withdrawal(malformed: bool) -> Result<()> {
    use commonfabric_core_protocol::protocol::{Positions, with_generation};
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let mut person = credentials(1);
    person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
    client.credentials = Arc::new(person);
    client.retention_ms = Some(60000);
    let replica = crate::Replica::open(dir.path(), &client.credentials, None, [4; 32], 65536)?;
    assert!(client.attach_replica(replica.clone())?);
    let space = client.principal().digest();
    let target = at(
        &client.home_address()?,
        Entity::Row([6; 32]),
        vec!["items".into()],
    )?;
    let respond = async {
        describe_target(&mut peer, space).await?;
        let (ClientMessage::Subscribe(request), _) =
            ClientMessage::decode_read(&binary(&mut peer).await?)?
        else {
            panic!("Expected a subscription")
        };
        let mut ids = Writer::payload();
        ids.u32(request.sub_id).unwrap();
        ids.bytes(&[6; 32]).unwrap();
        ids.bytes(&[5; 32]).unwrap();
        ids.u32(request.view + u32::from(malformed)).unwrap();
        ids.byte(0).unwrap();
        let dictionaries = Dictionaries {
            identifiers: ids.finish(),
            ..Default::default()
        };
        let first = ServerMessage::First(FirstMessage {
            seq: 3,
            sub_id: request.sub_id,
            request_id: request.request_id,
            positions: Default::default(),
            dictionaries: dictionaries.clone(),
            rows: vec![0; 8],
            support_rows: vec![],
            changes: None,
        });
        send(&mut peer, 0, with_generation(first.encode()?, 1)?).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((request.sub_id, dictionaries))
    };
    let hold = crate::replica::Hold::new(&client, &target, &json!({}), &Read::default())
        .await?
        .unwrap();
    let open = async {
        Ok(client
            .follow_tracked(&target, Read::default(), Some(hold.clone()))
            .await?)
    };
    let ((sub_id, dictionaries), mut hidden) = tokio::try_join!(respond, open)?;
    if malformed {
        replica.flush()?;
        assert_eq!(replica.database()?.checkpoint()?, 1);
        assert!(hidden.labeled().await.is_err());
        hold.remove();
        replica.flush()?;
        assert_eq!(replica.database()?.checkpoint()?, 1);

        // A later server refusal still fences any intervening authorized
        // read, even if retention already abandoned this malformed stream.
        let end = FrameMessage {
            seq: 4,
            ..Default::default()
        };
        let mut sequence = 3;
        client.routes.dispatch(
            end.encode_batch(1, &[(sub_id, sub_id)])?.into(),
            &mut sequence,
        )?;
        replica.flush()?;
        assert_eq!(replica.database()?.checkpoint()?, 2);
        hold.remove();
        replica.flush()?;
        assert_eq!(replica.database()?.checkpoint()?, 2);
        return Ok(());
    }
    // Drive the dispatcher directly so each write finishes before the next
    // packet. Only the host's 32-packet inbox should overflow.
    let mut sequence = 3;
    for seq in 4..=36 {
        let frame = FrameMessage {
            seq,
            dictionaries: dictionaries.clone(),
            deltas: vec![SubscriptionDelta {
                sub_id,
                request_id: None,
                positions: Positions {
                    space: seq,
                    user: None,
                },
                delta: vec![],
            }],
            ..Default::default()
        };
        client
            .routes
            .dispatch(frame.encode_batch(1, &[])?.into(), &mut sequence)?;
        replica.flush()?;
    }
    let checkpoint = || -> Result<u64> { replica.database()?.checkpoint() };
    assert_eq!(checkpoint()?, 0);
    let end = FrameMessage {
        seq: 37,
        ..Default::default()
    };
    client.routes.dispatch(
        end.encode_batch(1, &[(sub_id, sub_id)])?.into(),
        &mut sequence,
    )?;
    replica.flush()?;
    assert_eq!(checkpoint()?, 1);
    drop(hidden);
    replica.flush()?;
    assert_eq!(checkpoint()?, 1);
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn metadata_only_registration_observes_revocation_but_never_retains_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let server = SigningKey::from_seed(&[2; 32]);
    for reason in ["authority", "features"] {
        for closed in [false, true] {
            let (mut client, _peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
            let mut person = credentials(1);
            person.deployment = Some(server.did().clone());
            client.credentials = Arc::new(person);
            client.retention_ms = Some(60_000);
            let mut body = json!({"identity":server.did().as_str(),"validFor":60_000});
            commonfabric_core_protocol::lifecycle::sign_description(
                &server,
                "localhost",
                &mut body,
            )?;
            client.discovery = Some(Arc::new(crate::replica::Discovery {
                observed: crate::now(),
                origin: "ws://localhost".into(),
                body,
            }));
            let replica =
                crate::Replica::open(dir.path(), &client.credentials, None, [4; 32], 65536)?;
            let failure = crate::Failure(json!({"reason":reason}));
            if closed {
                client.routes.close(Some(&failure));
                assert!(client.cache_server_description(&replica).is_err());
            } else {
                assert!(replica.permit_lifetime(Some(10_000))?);
                client.cache_server_description(&replica)?;
                assert!(replica.permit_lifetime(Some(10_000))?);
                replica.flush()?;
                assert!(replica.server_description("ws://localhost")?.is_some());
                assert!(client.output_replica().is_none());
                client.routes.close(Some(&failure));
            }
            assert!(replica.locally_retired());
            assert!(replica.server_description("ws://localhost").is_err());
            replica.erase()?;
        }
    }
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn rejected_metadata_registration_cannot_retire_another_writers_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    let mut person = credentials(1);
    person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
    client.credentials = Arc::new(person);
    client.retention_ms = None;
    client.discovery = Some(Arc::new(crate::replica::Discovery {
        observed: crate::now(),
        origin: "ws://localhost".into(),
        body: json!({}),
    }));
    let open = |root: &std::path::Path| {
        crate::Replica::open(root, &client.credentials, None, [4; 32], 65536)
    };
    let other = tempfile::tempdir()?;
    let rows = open(other.path())?;
    assert!(rows.permit_lifetime(Some(10_000))?);
    let metadata = open(dir.path())?;
    client.cache_server_description(&metadata)?;
    assert!(client.cache_server_description(&rows).is_err());
    assert!(!rows.is_invalid());
    client.routes.close(None);
    assert!(client.cache_server_description(&rows).is_err());
    assert!(!rows.is_invalid());
    Ok(())
}

#[tokio::test]
async fn held_plans_yield_to_the_routed_message_limit() -> Result<()> {
    use commonfabric_core_protocol::protocol::{SubscribeMessage, ViewWindow};
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    client.session = 1;
    let mut request = SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: vec![7; 32],
        instance: vec![8; 32],
        view: 19,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    };
    let cold = client.encode_mount(&mut request)?;
    request.held_plan_hashes.push([3; 32]);
    let warm = client.encode_mount(&mut request)?;
    assert!(warm.len() > cold.len());
    client.limits.message = warm.len() as u32;
    assert_eq!(client.encode_mount(&mut request)?, cold);
    assert!(request.held_plan_hashes.is_empty());
    Ok(())
}

#[cfg(feature = "replica")]
fn retained_projection(count: u8) -> Vec<u8> {
    let mut out = Writer::payload();
    for word in [0, 1, 17, 0, 1 + 2 * u32::from(count)] {
        out.u32(word).unwrap();
    }
    out.byte(3).unwrap();
    out.u32(0).unwrap();
    commonfabric_core_protocol::payload::evidence::encode(
        &mut out,
        &commonfabric_core_kernel::Label::default(),
    )
    .unwrap();
    for index in 0..count {
        let id = [index + 10; 32];
        out.byte(1).unwrap();
        out.bytes(&id).unwrap();
        out.u32(u32::from(index)).unwrap();
        out.byte(2).unwrap();
        out.bytes(&id).unwrap();
        out.byte(1).unwrap();
        out.u32(0).unwrap();
        // One labeled optional title with no value.
        out.u32(1).unwrap();
        out.u32(1).unwrap();
        out.bytes(&[1, 0, 0]).unwrap();
        out.u32(1).unwrap();
        out.u32(0).unwrap();
        out.u32(0).unwrap();
    }
    out.finish()
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn a_corrupt_reopen_retries_once_and_the_new_window_survives_restart() -> Result<()> {
    use commonfabric_core_protocol::protocol::{Positions, SubscribeMessage, with_generation};
    let dir = tempfile::tempdir()?;
    for round in 0..5u8 {
        let (mut client, mut peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
        let mut person = credentials(1);
        person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
        client.credentials = Arc::new(person);
        client.retention_ms = Some(60000);
        let replica = crate::Replica::open(dir.path(), &client.credentials, None, [4; 32], 65536)?;
        assert!(client.attach_replica(replica.clone())?);
        let space = client.principal().digest();
        let target = at(
            &client.home_address()?,
            Entity::Row([6; 32]),
            vec!["items".into()],
        )?;
        let count = 40 - round;
        let page = |request: &SubscribeMessage, seq| {
            let mut ids = Writer::payload();
            ids.u32(request.sub_id).unwrap();
            ids.bytes(&[6; 32]).unwrap();
            ids.bytes(&[5; 32]).unwrap();
            ids.u32(request.view).unwrap();
            ids.byte(0).unwrap();
            FirstMessage {
                seq,
                sub_id: request.sub_id,
                request_id: request.request_id,
                positions: Positions {
                    space: u64::from(round) + 1,
                    user: None,
                },
                dictionaries: Dictionaries {
                    identifiers: ids.finish(),
                    ..Default::default()
                },
                rows: retained_projection(count),
                support_rows: vec![],
                changes: None,
            }
        };
        let respond = async {
            describe_target(&mut peer, space).await?;
            let (ClientMessage::Subscribe(request), options) =
                ClientMessage::decode_read(&binary(&mut peer).await?)?
            else {
                panic!("Expected subscription")
            };
            let mut first = page(&request, 3);
            if round > 0 {
                let offer = options.row_offer.expect("Complete retained window");
                first.rows = offer.compress(&first, request.positions.unwrap()).unwrap();
                if matches!(round, 2 | 3) {
                    first.rows[4] ^= 1;
                }
            } else {
                assert!(options.row_offer.is_none());
            }
            send(
                &mut peer,
                0,
                with_generation(ServerMessage::First(first).encode()?, 1)?,
            )
            .await?;
            if matches!(round, 2 | 3) {
                resolve_target(&mut peer, space, 4).await?;
                let next = binary(&mut peer).await?;
                let (ClientMessage::Subscribe(retry), opts) = ClientMessage::decode_read(&next)?
                else {
                    panic!("Expected cold retry")
                };
                assert_ne!(retry.sub_id, request.sub_id);
                assert!(
                    retry.positions.is_none()
                        && opts.row_offer.is_none()
                        && opts.row_image.is_none()
                );
                let (retry, seq) = if round == 3 {
                    let busy = RefusalMessage {
                        seq: 5,
                        sub_id: retry.sub_id,
                        request_id: retry.request_id,
                        reason: commonfabric_core_protocol::protocol::Refusal::Busy {
                            retry_after_ms: 1,
                        },
                    };
                    send(&mut peer, 0, ServerMessage::Refusal(busy).encode()?).await?;
                    resolve_target(&mut peer, space, 6).await?;
                    let again = subscription(&mut peer).await?;
                    assert!(again.positions.is_none());
                    (again, 7)
                } else {
                    (retry, 5)
                };
                send(
                    &mut peer,
                    0,
                    with_generation(ServerMessage::First(page(&retry, seq)).encode()?, 1)?,
                )
                .await?;
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(request.sub_id)
        };
        let receive = async {
            let mut follow = client
                .read_export(&target, &json!({}), Read::default(), false)
                .await?;
            let actual = follow.labeled().await?;
            assert_eq!(
                actual.json["projection"],
                hex::encode(retained_projection(count))
            );
            Ok(follow)
        };
        let (sub, _follow) = tokio::try_join!(respond, receive)?;
        replica.flush()?;
        let snapshot = replica
            .load(&target, &json!({}), &Read::default())?
            .unwrap()
            .snapshot;
        assert_eq!(snapshot["position"], round + 1);
        assert_eq!(
            snapshot["rows"].as_array().unwrap().len(),
            usize::from(count)
        );
        if round == 4 {
            let ended = FrameMessage {
                seq: 4,
                ..Default::default()
            };
            let mut sequence = 3;
            client
                .routes
                .dispatch(ended.encode_batch(1, &[(sub, sub)])?.into(), &mut sequence)?;
            replica.flush()?;
            assert!(
                replica
                    .load(&target, &json!({}), &Read::default())?
                    .is_none()
            );
        }
    }
    Ok(())
}

#[cfg(feature = "replica")]
#[tokio::test]
async fn row_offers_yield_to_the_routed_message_limit() -> Result<()> {
    use commonfabric_core_ir::plan::PlanHash;
    use commonfabric_core_protocol::protocol::{
        ReadOptions, SubscribeMessage, ViewWindow, catch_up::RowOffer,
    };
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = signed_session(Journal(dir.path().to_owned()), true).await?;
    client.session = 1;
    let request = SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: vec![7; 32],
        instance: vec![8; 32],
        view: 17,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 40,
        },
        held_plan_hashes: vec![],
        positions: Some(Default::default()),
        include_changes: false,
    };
    let rows = retained_projection(40);
    let mut options = ReadOptions {
        rows: true,
        generation: Some(1),
        row_image: Some(commonfabric_core_identity::sha256(&rows)),
        row_offer: RowOffer::new(PlanHash([5; 32]), &rows),
        ..Default::default()
    };
    assert!(options.row_offer.is_some());
    client.limits.message = request.encode_read(&options)?.len() as u32;
    let smaller = client.encode_rows(request.clone(), &mut options)?;
    assert!(options.row_offer.is_none() && options.row_image.is_some());
    assert_eq!(smaller, request.encode_read(&options)?);
    client.limits.message = smaller.len() as u32;
    let cold = client.encode_rows(request, &mut options)?;
    let (ClientMessage::Subscribe(sub), opts) = ClientMessage::decode_read(&cold)? else {
        panic!("Expected cold subscription")
    };
    assert!(sub.positions.is_none() && opts.generation.is_none() && opts.row_image.is_none());
    Ok(())
}
