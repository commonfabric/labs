//! Connecting again after a session ends, and answers that this client does
//! not know.

use super::*;
use commonfabric_core_protocol::{
    outcome::Response,
    outcome_query::{OutcomeQuery, Settled, SettledState},
    protocol::{Outcome, RefusalMessage},
    resolve::Resolve,
    space::{Create, CreateResult, Created},
};
use futures_util::FutureExt;

/// A number that no version defines.
const LATER: u8 = 200;

/// The value of the first extension field of a control message.
const REASON: usize = 10 + 4 + 5;

fn closing(reason: u8, retry_after_ms: Option<u32>) -> Vec<u8> {
    let message = Control::Closing {
        reason: Closing::Restart,
        retry_after_ms,
    };
    let mut bytes = message.encode().unwrap();
    bytes[REASON] = reason;
    bytes
}

/// The reply to event `id` with a kind of outcome that no version defines.
fn unknown_reply(seq: u64, id: Id) -> Vec<u8> {
    let mut bytes = event_reply(seq, id, Outcome::Busy { retry_after_ms: 77 });
    let known = Response::Busy { retry_after_ms: 77 }.encode().unwrap();
    let at = bytes.windows(known.len()).position(|part| part == known);
    bytes[at.unwrap()] = LATER;
    bytes
}

/// The refusal of a request, with the number of its reason.
fn refusal(seq: u64, request_id: u32, reason: u8) -> Vec<u8> {
    let refusal = ServerMessage::Refusal(RefusalMessage {
        seq,
        sub_id: 0,
        request_id,
        reason: Refusal::Refused,
    });
    let mut bytes = refusal.encode().unwrap();
    // The reason stands before the count of the extension fields.
    let at = bytes.len() - 5;
    bytes[at] = reason;
    bytes
}

fn verb(client: &Client) -> Result<crate::Address> {
    crate::at(
        &client.home_address()?,
        crate::Entity::Row([6; 32]),
        vec!["reset".into()],
    )
}

#[tokio::test]
async fn t_conn_19_an_unknown_outcome_is_uncertain_and_is_not_sent_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let (client, mut peer) = journal_session(journal.clone()).await?;
    let target = verb(&client)?;
    let (id, other) = ([7; 32], [8; 32]);
    let respond = async {
        describe_target(&mut peer, client.principal().digest()).await?;
        assert_eq!(signed_call(&mut peer).await?, id);
        send(&mut peer, 0, unknown_reply(3, id)).await?;
        // The person asks for it again, and the server knows nothing of it.
        let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
        assert_eq!(query.client_event_id, id);
        let settled = Settled {
            seq: 4,
            request_id: query.request_id,
            state: SettledState::NotRecorded {
                trimmed_before_ms: 0,
            },
        };
        send(&mut peer, 0, settled.encode().unwrap()).await?;
        // The next message is another request, not the call again.
        let create = Create::decode(&binary(&mut peer).await?).unwrap();
        let mut bytes = Created {
            seq: 5,
            request_id: create.request_id,
            result: CreateResult::Refused,
        }
        .encode()
        .unwrap();
        *bytes.last_mut().unwrap() = LATER;
        send(&mut peer, 0, bytes).await
    };
    let mut caller = client.clone();
    let call = async {
        let mut statuses = Vec::new();
        for reply in [
            caller
                .call(&target, json!({}), id, &mut |_| Ok(false))
                .await?,
            caller.replay(id).await?,
            caller.create(true, None, other).await?,
        ] {
            statuses.push(reply["status"].clone());
        }
        Ok(statuses)
    };
    let (statuses, ()) = timeout(TIMEOUT, async { tokio::try_join!(call, respond) }).await??;
    assert_eq!(statuses, ["uncertain"; 3]);
    // Both events stay in the journal, for the next session to ask about.
    let pending = journal.list(true)?;
    assert_eq!(pending.len(), 2);
    assert!(journal.holds(id)? && journal.holds(other)?);
    Ok(())
}

#[tokio::test]
async fn t_conn_19_an_unknown_answer_about_an_event_leaves_it_uncertain() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = verb(&client)?;
    for (seq, refused) in [(1, false), (2, true)] {
        let respond = async {
            let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
            let bytes = if refused {
                refusal(seq, query.request_id, LATER)
            } else {
                let settled = Settled {
                    seq,
                    request_id: query.request_id,
                    state: SettledState::Admitted,
                };
                let mut bytes = settled.encode().unwrap();
                *bytes.last_mut().unwrap() = LATER;
                bytes
            };
            send(&mut peer, 0, bytes).await
        };
        let query = client.query(&address, [1; 32], [2; 32]);
        let (state, ()) = tokio::try_join!(query, respond)?;
        assert_eq!(state["status"], "uncertain");
    }
    Ok(())
}

#[tokio::test]
async fn t_conn_19_an_unknown_refusal_ends_only_its_request() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let mut reader = client.clone();
    let address = verb(&client)?;
    for (seq, reason, expected) in [
        (1, LATER, json!({"status":"refused","class":"unknown"})),
        (2, 0, json!({"status":"refused"})),
    ] {
        let respond = async {
            let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
            send(&mut peer, 0, refusal(seq, asked.request_id, reason)).await
        };
        let read = async {
            let error = reader.resolve(&address).await.unwrap_err();
            Ok(error.downcast::<Failure>().unwrap().0)
        };
        let (error, ()) = tokio::try_join!(read, respond)?;
        assert_eq!(error, expected);
        assert!(client.is_connected());
    }
    Ok(())
}

/// Calls a verb on a server that answers with a `closing`, and returns the
/// result with the time until the client connected again, if it did.
async fn call_a_closing_server(
    reason: u8,
    retry_after_ms: Option<u32>,
) -> Result<(Result<Json>, Option<Duration>)> {
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let authority = listener.local_addr()?.to_string();
    let description = signed_description(&server, &authority, "/ws".into())?;
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    let accept = async || {
        serve_description(&listener, &description).await?;
        let (mut peer, _) = accept_socket(&listener).await?;
        let open = challenge_for(&authority, &mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(peer)
    };
    let respond = async {
        let mut peer = accept().await?;
        describe_target(&mut peer, person.signer.did().digest()).await?;
        assert_eq!(signed_call(&mut peer).await?, id);
        send(&mut peer, 0, closing(reason, retry_after_ms)).await?;
        let closed = Instant::now();
        // The first attempt fails, and the second one has a longer wait.
        drop(listener.accept().await?);
        let mut peer = accept().await?;
        let waited = closed.elapsed();
        let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
        let Outcome::Receipt(mut receipt) = committed() else {
            panic!("Expected a receipt")
        };
        receipt.event = Some(id.to_vec());
        let settled = Settled {
            seq: 1,
            request_id: query.request_id,
            state: SettledState::Found(*receipt),
        };
        send(&mut peer, 0, settled.encode().unwrap()).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((peer, waited))
    };
    let call = async {
        let endpoint = format!("ws://{authority}");
        let mut client = Client::connect(&endpoint, person.clone(), journal, None).await?;
        let target = verb(&client)?;
        client
            .call(&target, json!({}), id, &mut |_| Ok(false))
            .await
    };
    let mut respond = std::pin::pin!(respond);
    let mut call = std::pin::pin!(call);
    tokio::select! {
        served = &mut respond => {
            let (_peer, waited) = served?;
            Ok((call.await, Some(waited)))
        }
        result = &mut call => {
            // Without an attempt the server still waits for one.
            let served = respond.now_or_never().transpose()?;
            Ok((result, served.map(|(_, waited)| waited)))
        }
    }
}

#[tokio::test]
async fn t_conn_18_a_call_goes_on_after_a_closing_that_allows_it() -> Result<()> {
    for (reason, stated, least) in [
        // The two waits of the client itself.
        (0, None, 750),
        (1, None, 750),
        // The stated time stands in place of the first of them.
        (0, Some(900), 1_400),
        (LATER, Some(900), 1_400),
    ] {
        let served = timeout(TIMEOUT, call_a_closing_server(reason, stated)).await?;
        let (reply, waited) = served?;
        assert_eq!(reply?["status"], "committed", "{reason}");
        let waited = waited.unwrap();
        assert!(
            waited >= Duration::from_millis(least),
            "{reason} {waited:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn t_conn_18_a_call_stops_after_any_other_closing() -> Result<()> {
    for (number, reason, stated) in [
        (2, "authority", Some(1)),
        (3, "features", Some(1)),
        (4, "protocol", Some(1)),
        (LATER, "unknown", None),
    ] {
        let served = timeout(TIMEOUT, call_a_closing_server(number, stated)).await?;
        let (result, waited) = served?;
        let error = result.unwrap_err().downcast::<Failure>().unwrap().0;
        assert_eq!(error["status"], "closing");
        assert_eq!(error["reason"], reason);
        assert_eq!(waited, None, "{reason}");
    }
    Ok(())
}

#[tokio::test]
async fn t_conn_18_an_unknown_closing_leaves_the_other_session_open() -> Result<()> {
    let (socket, mut peer) = pair().await?;
    let server = SigningKey::from_seed(&[2; 32]);
    let person = Arc::new(credentials(1));
    let respond = async {
        let open = challenge(&mut peer, &server, 1, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 0, 60000).await?;
        assert_eq!(binary(&mut peer).await?, Further.encode());
        let open = challenge(&mut peer, &server, 2, &person, None).await?;
        welcome(&mut peer, &server, open, person.signer.did(), 7, 60000).await?;
        send(&mut peer, 0, closing(LATER, None)).await?;
        let asked = binary(&mut peer).await?;
        assert_eq!(Routing::decode(&asked).unwrap().session, 7);
        let settled = Settled {
            seq: 1,
            request_id: OutcomeQuery::decode(&asked).unwrap().request_id,
            state: SettledState::Admitted,
        };
        send(&mut peer, 7, settled.encode().unwrap()).await
    };
    let clients = async {
        let first = Client::authenticate(
            socket,
            "localhost".into(),
            destination(&server)?,
            person.clone(),
            None,
            None,
        )
        .await?;
        let mut ended = first.routes.listen_for_close();
        let mut other = first.open_further_session(person.clone()).await?;
        ended.recv().await.unwrap().unwrap_err();
        assert!(!first.is_connected() && other.is_connected());
        assert_eq!(first.ended().map(|end| end.by_itself), Some(false));
        assert_eq!(other.ended(), None);
        let address = verb(&other)?;
        let state = other.query(&address, [1; 32], [2; 32]).await?;
        assert_eq!(state["status"], "admitted");
        Ok(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, clients) }).await??;
    Ok(())
}
