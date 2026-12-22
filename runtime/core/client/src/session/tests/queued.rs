//! Sends offline calls over a scripted session whose plan and clock have moved on.

use super::*;
use crate::{Address, Entity, Replica, at};
use commonfabric_core_protocol::{
    outcome::ObservationLabel,
    outcome_query::{OutcomeQuery, Settled, SettledState},
};

struct Peer {
    dir: tempfile::TempDir,
}

impl Peer {
    fn new() -> Result<Self> {
        Ok(Self {
            dir: tempfile::tempdir()?,
        })
    }

    fn replica(&self) -> Result<Replica> {
        let mut person = credentials(1);
        person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
        Replica::open(self.dir.path(), &person, None, [4; 32], 65536)
    }

    /// A new lease that keeps outputs, on the same journal and replica.
    async fn connect(&self) -> Result<(Client, Socket, Replica)> {
        let journal = Journal(self.dir.path().join("journal"));
        let (mut client, socket) = signed_session(journal, true).await?;
        let mut person = credentials(1);
        person.deployment = Some(SigningKey::from_seed(&[2; 32]).did().clone());
        client.credentials = Arc::new(person);
        client.retention_ms = Some(60_000);
        let replica = self.replica()?;
        assert!(client.attach_replica(replica.clone())?);
        Ok((client, socket, replica))
    }
}

fn verb(client: &Client) -> Result<Address> {
    at(
        &client.home_address()?,
        Entity::Row([6; 32]),
        vec!["reset".into()],
    )
}

/// Answers one lookup with the messages numbered `seq` and `seq + 1`.
async fn describe(peer: &mut Socket, seq: u64, client: &Client, plan: u8) -> Result<()> {
    let public = Some(ObservationLabel {
        id: 1,
        label: Default::default(),
    });
    describe_version(peer, seq, client.principal().digest(), [plan; 32], public).await
}

/// The event ID, creation time and plan of the signed call the peer receives next.
async fn received(peer: &mut Socket) -> Result<(Vec<u8>, u64, Id)> {
    let bytes = binary(peer).await?;
    let Ok(signed) = interaction::Signed::decode(&bytes) else {
        panic!("Expected a signed call and not message kind {}", bytes[5])
    };
    let interaction::Body::Invoke(call) = signed.body else {
        panic!("Expected a signed verb call")
    };
    let interaction::Action::Event(event) = call.action else {
        panic!("Expected an event")
    };
    Ok((call.client_event_id, call.created_at_ms, event.plan_hash))
}

#[tokio::test]
async fn a_queued_call_states_the_plan_it_was_prepared_for_after_an_update() -> Result<()> {
    let device = Peer::new()?;
    let (mut client, mut peer, replica) = device.connect().await?;
    let address = verb(&client)?;
    let id = [7; 32];
    let reader = client.clone();
    let serve = async {
        describe(&mut peer, 1, &reader, 5).await?;
        describe(&mut peer, 3, &reader, 8).await?;
        let (event, _, plan) = received(&mut peer).await?;
        assert_eq!((event.as_slice(), plan), (&id[..], [5; 32]));
        send(&mut peer, 0, event_reply(5, id, committed())).await
    };
    let queue = async {
        client.prepare_offline_call(&address).await?;
        replica.enqueue_call(&address, &json!({}), id)?;
        client.send_queued().await
    };
    let ((), sent) = timeout(TIMEOUT, async { tokio::try_join!(serve, queue) }).await??;
    assert_eq!(sent.unwrap().json["status"], "committed");
    assert!(replica.queued_calls()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_call_cut_off_while_being_sent_is_resent_unchanged_after_an_update() -> Result<()> {
    let device = Peer::new()?;
    let id = [7; 32];
    let (mut client, mut peer, replica) = device.connect().await?;
    let address = verb(&client)?;
    let reader = client.clone();
    let serve = async {
        describe(&mut peer, 1, &reader, 5).await?;
        describe(&mut peer, 3, &reader, 5).await?;
        let first = received(&mut peer).await?;
        drop(peer);
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(first)
    };
    let queue = async {
        client.prepare_offline_call(&address).await?;
        replica.enqueue_call(&address, &json!({}), id)?;
        assert!(client.send_queued().await.is_err());
        Result::Ok(())
    };
    let (first, ()) = timeout(TIMEOUT, async { tokio::try_join!(serve, queue) }).await??;
    assert_eq!(replica.queued_calls()?[0]["status"], "uncertain");

    let (mut client, mut peer, replica) = device.connect().await?;
    let reader = client.clone();
    let serve = async {
        let query = OutcomeQuery::decode(&binary(&mut peer).await?).unwrap();
        assert_eq!(query.client_event_id, id);
        let missing = Settled {
            seq: 1,
            request_id: query.request_id,
            state: SettledState::NotRecorded {
                trimmed_before_ms: 0,
            },
        };
        send(&mut peer, 0, missing.encode().unwrap()).await?;
        describe(&mut peer, 2, &reader, 8).await?;
        assert_eq!(received(&mut peer).await?, first);
        send(&mut peer, 0, event_reply(4, id, committed())).await
    };
    let resend = client.send_queued();
    let ((), sent) = timeout(TIMEOUT, async { tokio::try_join!(serve, resend) }).await??;
    assert_eq!(sent.unwrap().json["status"], "committed");
    assert!(replica.queued_calls()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_queued_call_is_sent_however_long_it_waited_or_the_clock_moved() -> Result<()> {
    let device = Peer::new()?;
    let (mut client, mut peer, replica) = device.connect().await?;
    let address = verb(&client)?;
    let [late, early] = [[7; 32], [8; 32]];
    let started = crate::now();
    let reader = client.clone();
    let serve = async {
        describe(&mut peer, 1, &reader, 5).await?;
        for (seq, id) in [(3, late), (6, early)] {
            describe(&mut peer, seq, &reader, 5).await?;
            let (event, created, _) = received(&mut peer).await?;
            assert_eq!(event, id);
            // The server first sees the call now, whatever the device's
            // clock said when the person made it.
            assert!((started..=crate::now()).contains(&created));
            send(&mut peer, 0, event_reply(seq + 2, id, committed())).await?;
        }
        Result::Ok(())
    };
    let queue = async {
        client.prepare_offline_call(&address).await?;
        // Store calls whose permission has ended, and one made before the
        // clock was set back.
        let probe = [1; 32];
        replica.enqueue_call(&address, &json!({}), probe)?;
        {
            let mut db = replica.database()?;
            let mut waiting: Json = serde_json::from_slice(&db.calls()?[0].bytes)?;
            db.finish(probe, started, false, vec![0])?;
            waiting["prepared"]["expires"] = json!(started - 1);
            let bytes = serde_json::to_vec(&waiting)?;
            db.enqueue(late, started - 86_400_000, bytes.clone())?;
            db.enqueue(early, started + 86_400_000, bytes)?;
        }
        for call in replica.queued_calls()? {
            assert_eq!(call["status"], "waiting");
        }
        for _ in 0..2 {
            let sent = client.send_queued().await?.unwrap();
            assert_eq!(sent.json["status"], "committed", "{sent:?}");
        }
        Result::Ok(())
    };
    timeout(TIMEOUT, async { tokio::try_join!(serve, queue) }).await??;
    assert!(replica.queued_calls()?.is_empty());
    Ok(())
}
