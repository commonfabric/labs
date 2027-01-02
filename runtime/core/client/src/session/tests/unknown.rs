//! Answers that this client does not know.

use super::*;
use commonfabric_core_protocol::{
    describe::{Describe, Described, ExportKind},
    outcome::{Disposition, Outcome as Receipt, Response},
    outcome_query::{OutcomeQuery, Settled, SettledState},
    protocol::{EventOutcome, FrameMessage, Outcome, RefusalMessage},
    resolve::{Kind, Resolve, Resolved, ResolvedMessage},
    source::{SaveResult, SourceMessage, SourceResult},
    space::{Create, CreateResult, Created},
};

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
            // The server has no query for this event.
            caller.replay(other).await?,
        ] {
            statuses.push(reply["status"].clone());
        }
        Ok(statuses)
    };
    let (statuses, ()) = timeout(TIMEOUT, async { tokio::try_join!(call, respond) }).await??;
    assert_eq!(statuses, ["uncertain"; 4]);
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
        (
            1,
            LATER,
            json!({"status":"refused","class":"unknown","number":LATER}),
        ),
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

#[tokio::test]
async fn t_conn_19_an_unknown_closing_leaves_the_other_session_open() -> Result<()> {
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
        let address = verb(&other)?;
        let state = other.query(&address, [1; 32], [2; 32]).await?;
        assert_eq!(state["status"], "admitted");
        Ok(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(respond, clients) }).await??;
    Ok(())
}

/// Answers one `outcome` query about event `id`. No state is an unknown answer.
async fn answer_query(
    peer: &mut Socket,
    seq: u64,
    id: Id,
    state: Option<SettledState>,
) -> Result<()> {
    let bytes = binary(peer).await?;
    let query = OutcomeQuery::decode(&bytes).expect("Expected a query, not the event");
    assert_eq!(query.client_event_id, id);
    let settled = Settled {
        seq,
        request_id: query.request_id,
        state: state.clone().unwrap_or(SettledState::Admitted),
    };
    let mut bytes = settled.encode().unwrap();
    if state.is_none() {
        *bytes.last_mut().unwrap() = LATER;
    }
    send(peer, 0, bytes).await
}

const MISS: SettledState = SettledState::NotRecorded {
    trimmed_before_ms: 0,
};

/// Whichever way a session asks about an event, an unknown answer keeps it from
/// sending the event again and from giving it up. The next session may do both.
#[tokio::test]
async fn t_conn_19_an_event_with_an_unknown_answer_is_neither_sent_again_nor_given_up() -> Result<()>
{
    #[derive(Clone, Copy, Debug)]
    enum Way {
        Replay,
        Outcome,
        Retire,
        Probe,
    }
    async fn ask(client: &mut Client, way: Way, id: Id) -> Result<Json> {
        Ok(match way {
            Way::Replay => client.replay(id).await?,
            Way::Outcome => client.outcome(id).await?,
            Way::Probe => client.probe_labeled(id).await?.unwrap().json,
            Way::Retire => match client.retire(id).await? {
                crate::Retirement::Kept(outcome) => outcome.json,
                crate::Retirement::Unrecorded(unrecorded) => {
                    unrecorded.remove()?;
                    json!({"status":"given up"})
                }
            },
        })
    }
    let id = [7; 32];
    for first in [Way::Replay, Way::Outcome, Way::Retire, Way::Probe] {
        for second in [Way::Replay, Way::Outcome, Way::Retire] {
            let dir = tempfile::tempdir()?;
            let journal = Journal(dir.path().to_owned());
            cut_off_call(&journal, id).await?;
            let (mut client, mut peer) = journal_session(journal.clone()).await?;
            let respond = async {
                answer_query(&mut peer, 1, id, None).await?;
                answer_query(&mut peer, 2, id, Some(MISS)).await
            };
            let asked = async {
                Ok([
                    ask(&mut client, first, id).await?,
                    ask(&mut client, second, id).await?,
                ])
            };
            let (states, ()) =
                timeout(TIMEOUT, async { tokio::try_join!(asked, respond) }).await??;
            for state in states {
                assert_eq!(state["status"], "uncertain", "{first:?}, {second:?}");
                assert_eq!(state["number"], LATER, "{first:?}, {second:?}");
            }
            assert_eq!(journal.list(true)?.len(), 1, "{first:?}, {second:?}");

            let (mut next, mut peer) = journal_session(journal.clone()).await?;
            let respond = answer_query(&mut peer, 1, id, Some(MISS));
            let (state, ()) = tokio::try_join!(ask(&mut next, Way::Retire, id), respond)?;
            assert_eq!(state["status"], "given up");
        }
    }
    Ok(())
}

/// A `busy` answer to a question about an uncertain event is followed by the
/// question, not by the event.
#[tokio::test]
async fn t_conn_19_a_busy_server_is_asked_again_about_an_uncertain_event() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    cut_off_call(&journal, id).await?;
    let (mut client, mut peer) = journal_session(journal).await?;
    client.set_busy_retry(Some(crate::BusyRetry {
        max_wait: TIMEOUT,
        jitter_pct: 0,
        ..Default::default()
    }));
    let respond = async {
        answer_query(&mut peer, 1, id, None).await?;
        let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
        let busy = ServerMessage::Refusal(RefusalMessage {
            seq: 2,
            sub_id: 0,
            request_id: query.request_id,
            reason: Refusal::Busy { retry_after_ms: 1 },
        });
        send(&mut peer, 0, busy.encode().unwrap()).await?;
        answer_query(&mut peer, 3, id, Some(MISS)).await
    };
    let asked = async {
        client.replay(id).await?;
        client.replay(id).await
    };
    let (state, ()) = timeout(TIMEOUT, async { tokio::try_join!(asked, respond) }).await??;
    assert_eq!(state["status"], "uncertain");
    Ok(())
}

#[tokio::test]
async fn t_conn_19_a_known_outcome_settles_an_uncertain_event() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    cut_off_call(&journal, id).await?;
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    let fault = SettledState::Found(Receipt {
        not_kept: vec![],
        observation: None,
        event: Some(id.to_vec()),
        request: None,
        generation: 1,
        disposition: Disposition::Fault,
    });
    let respond = async {
        answer_query(&mut peer, 1, id, None).await?;
        answer_query(&mut peer, 2, id, Some(fault)).await?;
        answer_query(&mut peer, 3, id, Some(MISS)).await
    };
    let asked = async {
        client.replay(id).await?;
        let state = client.replay(id).await?;
        // The journal has the outcome, whatever the server says later.
        let crate::Retirement::Kept(kept) = client.retire(id).await? else {
            panic!("Expected the stored outcome")
        };
        assert_eq!(kept.json["status"], "fault");
        Ok(state)
    };
    let (state, ()) = timeout(TIMEOUT, async { tokio::try_join!(asked, respond) }).await??;
    assert_eq!(state["status"], "fault");
    assert!(journal.list(true)?.is_empty());
    Ok(())
}

/// The answer that the address of `asked` is the instance `[6; 32]`.
fn instance_found(seq: u64, space: Id, asked: Resolve) -> Vec<u8> {
    use commonfabric_core_ir::plan::{LineageId, PlanHash};
    let found = ResolvedMessage {
        seq,
        request_id: asked.request_id,
        result: Resolved::Found {
            kind: Kind::Instance {
                lineage: LineageId([4; 32]),
                plan: PlanHash([5; 32]),
            },
            space,
            entity: [6; 32],
            canonical: asked.address,
        },
    };
    found.encode().unwrap()
}

/// A request about an event gets an unknown answer while `replay`, which was
/// told that the server has no record of it, resolves the event's instances.
#[tokio::test]
async fn t_conn_19_a_replay_heeds_an_unknown_answer_to_another_request() -> Result<()> {
    use commonfabric_core_protocol::describe::{Field, Type};
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    client.manual_recovery();
    let target = verb(&client)?;
    let space = client.principal().digest();
    let item = crate::at(&client.home_address()?, crate::Entity::Row([6; 32]), vec![])?;
    let respond = async {
        let event = Type::Record(vec![Field {
            id: 1,
            name: "item".into(),
            ty: Type::Instance(1),
            optional: false,
            label: String::new(),
        }]);
        describe_verb(&mut peer, space, items_query(), event).await?;
        let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
        send(&mut peer, 0, instance_found(3, space, asked)).await?;
        assert_eq!(signed_call(&mut peer).await?, id);
        drop(peer);
        Result::Ok(())
    };
    let call = async {
        let args = json!({"item":item.to_string()});
        let result = client.call(&target, args, id, &mut |_| Ok(false)).await;
        assert!(result.is_err());
        Ok(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(call, respond) }).await??;

    let (mut client, mut peer) = journal_session(journal).await?;
    let mut other = client.clone();
    let (resolving, resolves) = tokio::sync::oneshot::channel();
    let (answered, answer) = tokio::sync::oneshot::channel();
    let respond = async {
        answer_query(&mut peer, 1, id, Some(MISS)).await?;
        let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
        resolving.send(()).unwrap();
        answer_query(&mut peer, 2, id, None).await?;
        answer.await?;
        send(&mut peer, 0, instance_found(3, space, asked)).await?;
        let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
        send(&mut peer, 0, instance_found(4, space, asked)).await
    };
    let ask = async {
        resolves.await?;
        let state = other.outcome(id).await?;
        answered.send(()).unwrap();
        Ok(state)
    };
    let (replayed, asked, ()) = timeout(TIMEOUT, async {
        tokio::try_join!(client.replay(id), ask, respond)
    })
    .await??;
    for state in [replayed, asked] {
        assert_eq!(state["status"], "uncertain");
        assert_eq!(state["number"], LATER);
    }
    Ok(())
}

/// A client neither gives up nor sends again an event about which the separate
/// session for its writes got an unknown answer.
#[tokio::test]
async fn t_conn_19_the_reading_session_heeds_an_unknown_answer_to_the_writing_one() -> Result<()> {
    let id = [7; 32];
    for called in [true, false] {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        if !called {
            cut_off_call(&journal, id).await?;
        }
        let (mut client, mut peer) = journal_session(journal.clone()).await?;
        let (writer, mut writer_peer) = journal_session(journal).await?;
        client.submit_through(Some(writer))?;
        let target = verb(&client)?;
        let space = client.principal().digest();
        let respond = async {
            let seq = if called {
                describe_target(&mut peer, space).await?;
                assert_eq!(signed_call(&mut writer_peer).await?, id);
                send(&mut writer_peer, 0, unknown_reply(1, id)).await?;
                3
            } else {
                answer_query(&mut writer_peer, 1, id, None).await?;
                1
            };
            answer_query(&mut peer, seq, id, Some(MISS)).await?;
            answer_query(&mut peer, seq + 1, id, Some(MISS)).await
        };
        let ask = async {
            let first = if called {
                client
                    .call(&target, json!({}), id, &mut |_| Ok(false))
                    .await?
            } else {
                client.writer.as_mut().unwrap().outcome(id).await?
            };
            let crate::Retirement::Kept(kept) = client.retire(id).await? else {
                panic!("Expected that the event is not given up")
            };
            Ok([first, kept.json, client.replay(id).await?])
        };
        let (states, ()) = timeout(TIMEOUT, async { tokio::try_join!(ask, respond) }).await??;
        for state in states {
            assert_eq!(state["status"], "uncertain", "{called}");
            assert_eq!(state["number"], LATER, "{called}");
        }
    }
    Ok(())
}

/// A session for writes that stays open while the reading session is replaced
/// does not send again an event about which it got an unknown answer.
#[tokio::test]
async fn t_conn_19_a_writing_session_keeps_its_unknown_answer_for_a_new_reading_one() -> Result<()>
{
    let id = [7; 32];
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    cut_off_call(&journal, id).await?;
    let (mut client, _peer) = journal_session(journal.clone()).await?;
    let (writer, mut writer_peer) = journal_session(journal.clone()).await?;
    client.submit_through(Some(writer))?;
    let mut writer = *client.writer.take().unwrap();
    let (first, ()) = timeout(TIMEOUT, async {
        tokio::try_join!(
            writer.outcome(id),
            answer_query(&mut writer_peer, 1, id, None)
        )
    })
    .await??;
    drop(client);

    let (mut client, mut peer) = journal_session(journal).await?;
    client.submit_through(Some(writer))?;
    // Attaching the same session again keeps the answer too.
    let writer = client.writer.as_deref().cloned();
    client.submit_through(writer)?;
    let (replayed, ()) = timeout(TIMEOUT, async {
        tokio::try_join!(
            client.replay(id),
            answer_query(&mut peer, 1, id, Some(MISS))
        )
    })
    .await??;
    for state in [first, replayed] {
        assert_eq!(state["status"], "uncertain");
        assert_eq!(state["number"], LATER);
    }
    Ok(())
}

/// Resolves the target of an edit, and returns the edit that is sent then.
async fn accept_edit(
    peer: &mut Socket,
    seq: u64,
    space: Id,
    id: interaction::Id,
) -> Result<Box<interaction::Event>> {
    let asked = Resolve::decode(&binary(peer).await?).unwrap();
    send(peer, 0, instance_found(seq, space, asked)).await?;
    let signed = interaction::Signed::decode(&binary(peer).await?).unwrap();
    let interaction::Body::Invoke(sent) = signed.body else {
        panic!("Expected an edit")
    };
    assert_eq!(sent.client_event_id, id);
    let interaction::Action::Event(event) = sent.action else {
        panic!("Expected an event")
    };
    Ok(event)
}

fn edit_reply(seq: u64, id: interaction::Id, kind: Outcome) -> Vec<u8> {
    ServerMessage::Frame(FrameMessage {
        seq,
        outcomes: vec![EventOutcome {
            client_event_id: id.to_vec(),
            kind,
        }],
        ..Default::default()
    })
    .encode()
    .unwrap()
}

/// A `Setter` neither sends an uncertain edit again nor holds back the next one.
#[tokio::test]
async fn t_conn_19_a_setter_goes_on_after_an_uncertain_edit() -> Result<()> {
    for answered in [Answered::Query, Answered::Edit, Answered::OtherQuery] {
        go_on_after_an_uncertain_edit(answered).await?;
    }
    Ok(())
}

/// The request about an edit that gets an unknown answer.
#[derive(Clone, Copy, PartialEq)]
enum Answered {
    /// The question of the `Setter`.
    Query,
    /// The edit.
    Edit,
    /// The question of another handle, after the answer to the `Setter`.
    OtherQuery,
}

async fn go_on_after_an_uncertain_edit(answered: Answered) -> Result<()> {
    use commonfabric_core_identity::sha256;
    let dir = tempfile::tempdir()?;
    let (mut client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    client.interaction.as_mut().unwrap().welcome = Some(interaction::Limits {
        micro_mac_key: [1; 32],
        seal_age_ms: 1000,
        max_unsealed_frames: 8,
        max_unsealed_bytes: 1024,
        seal_deadline_ms: 1000,
        render_validity_ms: 1000,
    });
    let address = client.home_address()?;
    let target = interaction::Target {
        instance: [6; 32],
        handler: 18,
        owning_row: None,
    };
    let mut setter = crate::burst::Setter::for_client(&client, &address, target, [5; 32])?;
    let (first, second) = ([1; 16], [2; 16]);
    let (key, now) = (credentials(1).signer, crate::now());
    setter.edit(&key, now, first, 1, 1, vec![1])?;
    setter.edit(&key, now, second, 2, 2, vec![2])?;
    setter.disconnect();
    assert_eq!(setter.pending().len(), 2);

    let mut other = client.clone();
    let (resolving, resolves) = tokio::sync::oneshot::channel();
    let (hears, heard) = tokio::sync::oneshot::channel();
    let ask = async {
        if answered == Answered::OtherQuery {
            resolves.await?;
            let state = other.query(&address, [9; 32], sha256(&first)).await?;
            assert_eq!(state["status"], "uncertain");
            hears.send(()).unwrap();
        }
        Ok(())
    };
    let space = client.principal().digest();
    let respond = async {
        let state = (answered != Answered::Query).then_some(MISS);
        answer_query(&mut peer, 1, sha256(&first), state).await?;
        let seq = match answered {
            Answered::Query => 2,
            Answered::Edit => {
                accept_edit(&mut peer, 2, space, first).await?;
                let mut bytes = edit_reply(3, first, Outcome::Busy { retry_after_ms: 77 });
                let busy = Response::Busy { retry_after_ms: 77 }.encode().unwrap();
                let at = bytes.windows(busy.len()).position(|part| part == busy);
                bytes[at.unwrap()] = LATER;
                send(&mut peer, 0, bytes).await?;
                4
            }
            Answered::OtherQuery => {
                let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
                resolving.send(()).unwrap();
                answer_query(&mut peer, 2, sha256(&first), None).await?;
                heard.await?;
                send(&mut peer, 0, instance_found(3, space, asked)).await?;
                4
            }
        };
        answer_query(&mut peer, seq, sha256(&second), Some(MISS)).await?;
        let event = accept_edit(&mut peer, seq + 1, space, second).await?;
        assert_eq!(event.after_burst_id, Some(first));
        let busy = Outcome::Busy { retry_after_ms: 77 };
        send(&mut peer, 0, edit_reply(seq + 2, second, busy)).await?;
        answer_query(&mut peer, seq + 3, sha256(&second), Some(MISS)).await?;
        accept_edit(&mut peer, seq + 4, space, second).await?;
        let fault = Outcome::Receipt(Box::new(Receipt {
            not_kept: vec![],
            observation: None,
            event: Some(second.to_vec()),
            request: None,
            generation: 1,
            disposition: Disposition::Fault,
        }));
        send(&mut peer, 0, edit_reply(seq + 5, second, fault)).await?;
        answer_query(&mut peer, seq + 6, sha256(&first), Some(MISS)).await
    };
    let recover = async {
        let mut statuses = vec![];
        for _ in 0..4 {
            let state = setter.recover_on(&mut client, &address).await?.unwrap();
            statuses.push((state["status"].clone(), state["after"]["status"].clone()));
        }
        Ok(statuses)
    };
    let (statuses, (), ()) =
        timeout(TIMEOUT, async { tokio::try_join!(recover, respond, ask) }).await??;
    let [uncertain, busy, fault] = ["uncertain", "busy", "fault"].map(|name| json!(name));
    assert_eq!(
        statuses,
        [
            (uncertain.clone(), Json::Null),
            (busy, uncertain.clone()),
            (fault, Json::Null),
            (uncertain, Json::Null),
        ]
    );
    let left: Vec<_> = setter.pending().iter().map(|edit| edit.burst_id).collect();
    assert_eq!(left, [first]);
    Ok(())
}

/// The message `one` with an unknown number where it differs from `other`.
fn later(one: Vec<u8>, other: Vec<u8>) -> Vec<u8> {
    let at = one.iter().zip(&other).position(|(one, other)| one != other);
    let mut bytes = one;
    bytes[at.unwrap()] = LATER;
    bytes
}

/// The answer to a save, with its receipt if it has a `disposition`.
fn save_result(result: SaveResult, disposition: Option<Disposition>) -> Vec<u8> {
    SourceMessage::SavePatternResult {
        seq: 1,
        request_id: 5,
        result,
        outcome: disposition.map(|disposition| {
            let receipt = Receipt {
                not_kept: vec![],
                observation: None,
                event: None,
                request: Some(5),
                generation: 1,
                disposition,
            };
            Box::new(receipt.into())
        }),
    }
    .encode()
    .unwrap()
}

/// The answer that a save is accepted, with a kind of outcome that no version
/// defines.
fn accepted_with_unknown_outcome() -> Vec<u8> {
    let accepted = |disposition| {
        let result = SaveResult::Accepted {
            plan_hash: [1; 32],
            sub_plan_hashes: vec![],
            lock: br#"{"lineage":"04"}"#.to_vec(),
            diagnostics: vec![],
        };
        save_result(result, Some(disposition))
    };
    later(
        accepted(Disposition::Fault),
        accepted(Disposition::PlanChanged),
    )
}

/// The recorded answer to a save can hold an unknown outcome. The save is then
/// uncertain for the rest of the session.
#[tokio::test]
async fn t_conn_19_an_unknown_outcome_in_a_recorded_save_is_remembered() -> Result<()> {
    use commonfabric_core_protocol::outcome::{Shown, Value};
    let dir = tempfile::tempdir()?;
    let journal = Journal(dir.path().to_owned());
    let id = [7; 32];
    let (mut client, mut peer) = journal_session(journal.clone()).await?;
    client.manual_recovery();
    let address = client.home_address()?;
    let save = crate::Save {
        bundle: crate::SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), String::new())].into(),
            lock: None,
        },
        condition: crate::Condition::First,
        check: false,
        update_lock: false,
        edits: vec![],
        event_id: id,
    };
    let respond = async {
        assert_eq!(signed_call(&mut peer).await?, id);
        drop(peer);
        Ok(())
    };
    let call = async {
        assert!(client.send_save(&address, save).await.is_err());
        Result::Ok(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(call, respond) }).await??;

    let (mut client, mut peer) = journal_session(journal).await?;
    let recorded = SettledState::Found(Receipt {
        not_kept: vec![],
        observation: None,
        event: Some(id.to_vec()),
        request: None,
        generation: 1,
        disposition: Disposition::Committed {
            positions: Default::default(),
            result: Shown::Value(Value::Bytes(accepted_with_unknown_outcome())),
            minted: vec![],
        },
    });
    let respond = async {
        answer_query(&mut peer, 1, id, Some(recorded)).await?;
        answer_query(&mut peer, 2, id, Some(MISS)).await
    };
    let ask = async {
        Ok([
            client.probe_labeled(id).await?.unwrap().json,
            client.replay(id).await?,
        ])
    };
    let (states, ()) = timeout(TIMEOUT, async { tokio::try_join!(ask, respond) }).await??;
    for state in states {
        assert_eq!(state["status"], "uncertain");
        assert_eq!(state["number"], LATER);
    }
    Ok(())
}

#[tokio::test]
async fn t_conn_19_an_unknown_answer_to_a_save_is_uncertain() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut client, _peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = client.home_address()?;
    let refused = save_result(SaveResult::Refused, None);
    let answer = later(refused.clone(), save_result(SaveResult::Fault, None));
    let nested = accepted_with_unknown_outcome();
    for (bytes, check, expected) in [
        (&answer, false, ("uncertain", Json::Null)),
        (&nested, false, ("uncertain", Json::Null)),
        // A check changes nothing.
        (&answer, true, ("refused", json!("unknown"))),
        (&refused, false, ("refused", json!("not-found"))),
    ] {
        let reply = client.saved(bytes, [7; 32], check, &address)?;
        assert_eq!(reply["status"], expected.0);
        assert_eq!(reply["class"], expected.1);
        let number = if bytes == &refused {
            Json::Null
        } else {
            json!(LATER)
        };
        assert_eq!(reply["number"], number);
    }
    Ok(())
}

#[tokio::test]
async fn t_conn_19_an_unknown_answer_to_a_read_ends_only_that_read() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (client, mut peer) = journal_session(Journal(dir.path().to_owned())).await?;
    let address = verb(&client)?;
    let unknown = json!({"status":"refused","class":"unknown","number":LATER});
    let space = client.principal().digest();
    let mut reader = client.clone();

    let respond = async {
        let asked = SourceMessage::decode(&binary(&mut peer).await?).unwrap();
        let SourceMessage::FetchSource { request_id, .. } = asked else {
            panic!("Expected a request for a source")
        };
        let reply = |result| {
            SourceMessage::SourceReply {
                seq: 1,
                request_id,
                plan_hash: [5; 32],
                result,
            }
            .encode()
            .unwrap()
        };
        let bytes = later(reply(SourceResult::NoSource), reply(SourceResult::Refused));
        send(&mut peer, 0, bytes).await
    };
    let (reply, ()) = tokio::try_join!(reader.source(&address, [5; 32]), respond)?;
    for field in ["status", "class", "number"] {
        assert_eq!(reply[field], unknown[field]);
    }

    let found = |seq, asked: &Resolve, kind| {
        ResolvedMessage {
            seq,
            request_id: asked.request_id,
            result: Resolved::Found {
                kind,
                space,
                entity: [6; 32],
                canonical: asked.address.clone(),
            },
        }
        .encode()
        .unwrap()
    };
    let respond = async {
        // The kind of the target, then a kind in the description of a target.
        let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
        let bytes = later(found(2, &asked, Kind::Space), found(2, &asked, Kind::Row));
        send(&mut peer, 0, bytes).await?;
        let asked = Resolve::decode(&binary(&mut peer).await?).unwrap();
        let (lineage, plan) = (
            commonfabric_core_ir::plan::LineageId([4; 32]),
            commonfabric_core_ir::plan::PlanHash([5; 32]),
        );
        let kind = Kind::Instance { lineage, plan };
        send(&mut peer, 0, found(3, &asked, kind)).await?;
        let asked = Describe::decode(&binary(&mut peer).await?).unwrap();
        let described = |kind| {
            let export = commonfabric_core_protocol::describe::Export {
                kind,
                ..items_query()
            };
            Described {
                origins: None,
                existence: None,
                seq: 4,
                request_id: asked.request_id,
                lineage,
                plan_hash: plan,
                system: false,
                exports: vec![export],
                indexes: vec![],
            }
            .encode()
            .unwrap()
        };
        let bytes = later(described(ExportKind::View), described(ExportKind::Query));
        send(&mut peer, 0, bytes).await
    };
    let read = async {
        let mut found = vec![];
        found.push(reader.resolve(&address).await.unwrap_err());
        found.push(reader.describe(&address).await.unwrap_err());
        Ok(found)
    };
    let (errors, ()) = timeout(TIMEOUT, async { tokio::try_join!(read, respond) }).await??;
    for error in errors {
        assert_eq!(error.downcast::<Failure>().unwrap().0, unknown);
    }
    assert!(client.is_connected());
    Ok(())
}

#[test]
fn an_unknown_reason_is_named_with_its_number() {
    let reply = |bytes: Vec<u8>| {
        let error = control(&bytes).unwrap_err();
        error.downcast::<Failure>().unwrap().0
    };
    let unknown = reply(closing(LATER, Some(700)));
    assert_eq!(
        unknown,
        json!({"status":"closing","reason":"unknown","number":LATER,"retry_after_ms":700})
    );
    assert_eq!(
        reply(closing(0, None)),
        json!({"status":"closing","reason":"restart","retry_after_ms":null})
    );
    let refused = reply(
        Control::Refused {
            reason: Refused::Unavailable,
            features: vec![],
            retry_after_ms: None,
        }
        .encode()
        .map(|mut bytes| {
            bytes[REASON] = LATER;
            bytes
        })
        .unwrap(),
    );
    assert_eq!(
        (&refused["reason"], &refused["number"]),
        (&json!("unknown"), &json!(LATER))
    );
}
