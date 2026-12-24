//! A space shows each person the requests that they made, and takes the steps
//! of a harness that acts for them (EFFECT-84, EFFECT-85).

use super::{
    command::{Bench, bakery},
    stock::{call, connect, request_queue::key, scoped},
};
use commonfabric_core_client::{Client, Entity, Read, at};
use commonfabric_core_identity::{Covered, Scope};
use commonfabric_core_server::protocol::Outcome;
use commonfabric_core_store::{
    binding::Store,
    schema::admin::{Role, Subject},
};
use serde_json::{Value as Json, json};
use tokio::time::{Duration, sleep};

/// A served bakery that asked its owner's harness for one thing.
struct Asked {
    bench: Bench,
    /// The request in the form of an argument.
    id: String,
    next: u8,
}

impl Asked {
    async fn new(changes: &[(&str, &str)]) -> Self {
        let bench = Bench::start(&bakery(changes)).await;
        let outcome = bench.press(1, &[], None).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        let mut id = [0; 32];
        // The connector opens no lease yet, so the test does.
        let bench = bench.restart_after(|file| {
            let outbox = rusqlite::Connection::open(file).unwrap();
            let request = "SELECT idempotency_key FROM outbox";
            id = outbox.query_row(request, [], |r| r.get(0)).unwrap();
            drop(outbox);
            let mut store = Store::open(file).unwrap();
            store.write(|w| w.open_lease(id)).unwrap();
            store
                .set_member(Subject::Everyone, Some(Role::Reader))
                .unwrap();
            store.park().unwrap();
        });
        Self {
            bench: bench.await,
            id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
            next: 50,
        }
    }

    /// The columns of the request as `client` reads them, if it sees any.
    async fn seen(&self, client: &Client) -> Option<Json> {
        let view = at(
            &self.bench.requests,
            Entity::SpaceInstance,
            vec!["requests".into()],
        );
        let read = client.read_named(&view.unwrap(), Read::default()).await;
        row(&read.unwrap()).cloned()
    }

    async fn send(&mut self, client: &mut Client, verb: &str, args: Json) -> bool {
        self.next += 1;
        let mut named = json!({"requestId": self.id});
        named
            .as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        let verb = at(
            &self.bench.requests,
            Entity::SpaceInstance,
            vec![verb.into()],
        );
        let reply = call(client, verb.unwrap(), named, self.next).await;
        let status = reply["status"].as_str().unwrap();
        assert!(
            ["committed", "refused", "rejected"].contains(&status),
            "{reply}"
        );
        status == "committed"
    }

    async fn worker(&self, signer: u8, issuer: u8, readers: &[u8]) -> Client {
        connect(
            self.bench.dir.path(),
            self.bench.serving.addr,
            signer,
            issuer,
            readers,
        )
        .await
    }
}

/// Finds the first record that has the column `requestId`.
fn row(json: &Json) -> Option<&Json> {
    match json {
        Json::Object(fields) if fields.contains_key("requestId") => Some(json),
        Json::Object(fields) => fields.values().find_map(row),
        Json::Array(items) => items.iter().find_map(row),
        _ => None,
    }
}

#[tokio::test]
async fn t_effect_25_one_harness_of_the_person_carries_out_a_request() {
    let mut asked = Asked::new(&[]).await;
    let mut owner = asked.worker(1, 1, &[]).await;
    let waiting = asked.seen(&owner).await.unwrap();
    assert_eq!(waiting["requestId"], asked.id, "{waiting}");
    assert_eq!(waiting["state"], "waiting", "{waiting}");
    let prompt = waiting["promptParts"].as_str().unwrap();
    assert!(prompt.contains("Order bread"), "{waiting}");
    assert!(waiting.get("result").is_none(), "{waiting}");

    // Another writer of the space and their harness see and change nothing.
    let mut other = asked.worker(4, 4, &[]).await;
    let mut theirs = asked.worker(2, 4, &[]).await;
    for client in [&mut other, &mut theirs] {
        assert_eq!(asked.seen(client).await, None);
        for verb in ["claim-request", "cancel-request", "remove-request"] {
            assert!(!asked.send(client, verb, json!({})).await, "{verb}");
        }
    }

    let mut first = asked.worker(2, 1, &[]).await;
    let mut second = asked.worker(3, 1, &[]).await;
    let short = json!({"leaseMs": 1000});
    assert!(
        !asked
            .send(&mut first, "claim-request", json!({"leaseMs": 300_001}))
            .await
    );
    assert!(asked.send(&mut first, "claim-request", short).await);
    assert!(!asked.send(&mut second, "claim-request", json!({})).await);
    sleep(Duration::from_millis(1100)).await;
    let late = json!({"message": "late"});
    assert!(!asked.send(&mut first, "report-request", late).await);
    assert!(asked.send(&mut second, "claim-request", json!({})).await);
    assert!(!asked.send(&mut first, "renew-request", json!({})).await);
    let half = json!({"message": "half"});
    assert!(asked.send(&mut second, "report-request", half).await);
    let claimed = asked.seen(&owner).await.unwrap();
    assert_eq!(claimed["state"], "claimed", "{claimed}");
    assert_eq!(claimed["claims"], 2, "{claimed}");
    assert_eq!(claimed["milestone"], "half", "{claimed}");

    let result = r#"{"answer":"done"}"#;
    assert!(
        asked
            .send(&mut second, "settle-request", json!({"result": result}))
            .await
    );
    let settled = asked.seen(&owner).await.unwrap();
    assert_eq!(settled["state"], "settled", "{settled}");
    assert_eq!(settled["result"], result, "{settled}");
    assert!(!asked.send(&mut owner, "cancel-request", json!({})).await);
    // The pattern does not have its answer.
    assert!(!asked.send(&mut owner, "remove-request", json!({})).await);
    drop((owner, other, theirs, first, second));
    asked.bench.stop().await;
}

/// The answer is only for the person, so a harness that may read only public
/// values sees the prompt, and neither the state nor the result.
#[tokio::test]
async fn t_effect_26_a_session_sees_and_does_only_what_its_delegation_covers() {
    let change = (
        "agent<{ answer: string }>",
        "agent<PerUser<{ answer: string }>>",
    );
    let mut asked = Asked::new(&[change]).await;
    let mut public = asked.worker(2, 1, &[]).await;
    let seen = asked.seen(&public).await.unwrap();
    assert!(
        seen["promptParts"]
            .as_str()
            .unwrap()
            .contains("Order bread")
    );
    assert!(seen.get("state").is_none(), "{seen}");

    let verbs = Covered::Only(Default::default());
    let scope = Scope {
        verbs,
        ..Scope::ALL
    };
    let (dir, addr) = (asked.bench.dir.path(), asked.bench.serving.addr);
    let mut reader = scoped(dir, addr, 5, 1, &[1], scope).await;
    assert!(!asked.send(&mut reader, "claim-request", json!({})).await);
    assert_eq!(asked.seen(&reader).await.unwrap()["state"], "waiting");

    let mut private = asked.worker(3, 1, &[1]).await;
    assert!(asked.send(&mut private, "claim-request", json!({})).await);
    let result = json!({"result": "\"for me\""});
    assert!(asked.send(&mut private, "settle-request", result).await);
    let owner = asked.worker(1, 1, &[]).await;
    assert_eq!(asked.seen(&owner).await.unwrap()["result"], "\"for me\"");
    let seen = asked.seen(&public).await.unwrap();
    assert!(seen.get("result").is_none(), "{seen}");
    assert!(!asked.send(&mut public, "cancel-request", json!({})).await);
    drop((owner, private, public, reader));
    asked.bench.stop().await;
}

/// The first of a cancellation and a result to commit stands.
#[tokio::test]
async fn t_effect_27_a_canceled_request_takes_no_result() {
    let mut asked = Asked::new(&[]).await;
    let mut owner = asked.worker(1, 1, &[]).await;
    let mut worker = asked.worker(2, 1, &[]).await;
    assert!(asked.send(&mut worker, "claim-request", json!({})).await);
    assert!(asked.send(&mut owner, "cancel-request", json!({})).await);
    let result = json!({"result": "\"late\""});
    assert!(!asked.send(&mut worker, "settle-request", result).await);
    assert!(!asked.send(&mut worker, "claim-request", json!({})).await);
    let canceled = asked.seen(&owner).await.unwrap();
    assert_eq!(canceled["state"], "canceled", "{canceled}");
    drop((owner, worker));
    asked.bench.stop().await;
}
