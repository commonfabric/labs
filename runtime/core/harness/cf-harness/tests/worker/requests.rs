//! A space shows each person the requests that they made, and takes the steps
//! of a harness that acts for them (EFFECT-84, EFFECT-85).

use super::stock::{
    Deployment, address, call, connect, installed, instantiate, make_home, request_queue::*,
    scoped, serve_work, writes_openly,
};
use commonfabric_core_client::{Address, Client, Entity, Read, at};
use commonfabric_core_identity::{Covered, Scope};
use commonfabric_core_ir::plan::ExecutablePlan;
use commonfabric_core_server::directory::{CreationPolicy, system::HOME_ROOT};
use commonfabric_core_store::{
    binding::Store,
    members::{Role, Subject},
    outbox::OutboxResponse,
};
use serde_json::{Value as Json, json};
use tokio::time::{Duration, sleep};

/// A pattern that asks an agent once it has a wish.
const SHOP: &str = r#"
import { agent, handler, pattern, type Default, type MaxConfidentiality, type PatternState } from "@commonfabric/pattern-language";
interface State { wish: Default<string, "">; }
const ask = handler<{ text: string }, State>(({ text }, s) => { s.wish = text; });
export const Work = pattern((s: PatternState<State>) => {
  const wish = s.wish;
  const run = agent<{ answer: string }>(
    wish === "" ? undefined : { prompt: ["Help the person.", wish], ceiling: [] },
  );
  return { ask: ask(s), run };
});
"#;

/// A served shop that asked its owner's harness for one thing.
struct Asked {
    dir: tempfile::TempDir,
    plan: ExecutablePlan,
    queue: [u8; 32],
    serving: Deployment,
    requests: Address,
    /// The request in the form of an argument.
    id: String,
    /// The event of the last verb.
    event: u8,
}

impl Asked {
    /// Everybody can read the space, so a harness that reads only public values
    /// finds the request.
    async fn new(source: &str) -> Self {
        Self::in_space(source, true).await
    }

    async fn in_space(source: &str, everyone: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("public")).unwrap();
        let (plan, lineage) = install_work(root, source);
        if everyone {
            let mut store = Store::open(installed::path(root, 10)).unwrap();
            store
                .set_member(Subject::Everyone, Some(Role::Reader))
                .unwrap();
        }
        let queue = install_queue(root);
        home(root);
        installed::create(root, 4, &key(4), &HOME_ROOT.plan);
        let policy = CreationPolicy::default();
        let serving = serve_work(root, &plan, queue, &[], policy).await;
        let mut owner = connect(root, serving.addr, 1, 1, &[]).await;
        let requests = address(serving.addr, queue, "requests");
        make_home(&mut owner).await;
        instantiate(&mut owner, &requests, &lineage, json!({}), 29).await;
        let ask = at(&requests, Entity::Root, vec!["ask".into()]).unwrap();
        let reply = call(&mut owner, ask, json!({"text": "Order bread"}), 30).await;
        assert_eq!(reply["status"], "committed", "{reply}");
        drop(owner);
        stop(serving).await;

        // The connector opens no lease yet, so the test does.
        let file = installed::path(root, 10);
        let outbox = rusqlite::Connection::open(&file).unwrap();
        let request = "SELECT idempotency_key FROM outbox";
        let id: [u8; 32] = outbox.query_row(request, [], |r| r.get(0)).unwrap();
        drop(outbox);
        let mut store = Store::open(&file).unwrap();
        assert!(store.write(|w| w.open_lease(id)).unwrap());
        drop(store);
        let policy = CreationPolicy::default();
        let serving = serve_work(root, &plan, queue, &[], policy).await;
        Self {
            requests: address(serving.addr, queue, "requests"),
            serving,
            dir,
            plan,
            queue,
            id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
            event: 50,
        }
    }

    /// Stops the server, changes the closed space and starts another server.
    /// All clients have to connect again.
    async fn change(self, sql: &str) -> Self {
        stop(self.serving).await;
        let file = installed::path(self.dir.path(), 10);
        let store = rusqlite::Connection::open(file).unwrap();
        store.execute_batch(sql).unwrap();
        drop(store);
        let policy = CreationPolicy::default();
        let serving = serve_work(self.dir.path(), &self.plan, self.queue, &[], policy).await;
        Self {
            requests: address(serving.addr, self.queue, "requests"),
            serving,
            ..self
        }
    }

    /// The columns of the request as `client` reads them, if it sees any.
    async fn seen(&self, client: &Client) -> Option<Json> {
        let view = at(
            &self.requests,
            Entity::SpaceInstance,
            vec!["requests".into()],
        );
        let read = client.read_named(&view.unwrap(), Read::default()).await;
        row(&read.unwrap()).cloned()
    }

    /// Sends a verb as a new event and returns the class of a refusal, or the
    /// status of any other reply.
    async fn send(&mut self, client: &mut Client, verb: &str, args: Json) -> String {
        self.event += 1;
        self.repeat(client, verb, args).await
    }

    /// Sends the last event again, from a client that has not sent it.
    async fn repeat(&self, client: &mut Client, verb: &str, args: Json) -> String {
        let mut named = json!({"requestId": self.id});
        let args = args.as_object().unwrap().clone();
        named.as_object_mut().unwrap().extend(args);
        let verb = at(&self.requests, Entity::SpaceInstance, vec![verb.into()]);
        let reply = call(client, verb.unwrap(), named, self.event).await;
        let said = reply.get("class").unwrap_or(&reply["status"]);
        said.as_str().unwrap().to_owned()
    }

    async fn worker(&self, signer: u8, issuer: u8, readers: &[u8]) -> Client {
        connect(self.dir.path(), self.serving.addr, signer, issuer, readers).await
    }
}

async fn stop(serving: Deployment) {
    serving.stop.send(()).unwrap();
    serving.task.await.unwrap().unwrap();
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
    let mut asked = Asked::new(SHOP).await;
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
            assert_eq!(asked.send(client, verb, json!({})).await, "not-found");
        }
    }

    // The pattern declared the answer public, so a harness that may read the
    // person's own values writes nothing.
    let mut private = asked.worker(5, 1, &[1]).await;
    for verb in ["claim-request", "cancel-request", "remove-request"] {
        assert_eq!(asked.send(&mut private, verb, json!({})).await, "policy");
    }

    let mut first = asked.worker(2, 1, &[]).await;
    let mut second = asked.worker(3, 1, &[]).await;
    let long = json!({"leaseMs": 300_001});
    assert_eq!(
        asked.send(&mut first, "claim-request", long).await,
        "invalid"
    );
    let short = json!({"leaseMs": 1000});
    let claimed = asked.send(&mut first, "claim-request", short).await;
    assert_eq!(claimed, "committed");
    let taken = asked.send(&mut second, "claim-request", json!({})).await;
    assert_eq!(taken, "guard");
    sleep(Duration::from_millis(1100)).await;
    let late = json!({"message": "late"});
    let reported = asked.send(&mut first, "report-request", late).await;
    assert_eq!(reported, "guard");
    let claimed = asked.send(&mut second, "claim-request", json!({})).await;
    assert_eq!(claimed, "committed");
    let renewed = asked.send(&mut first, "renew-request", json!({})).await;
    assert_eq!(renewed, "guard");
    let half = json!({"message": "half"});
    for _ in 0..2 {
        let reported = asked.send(&mut second, "report-request", half.clone());
        assert_eq!(reported.await, "committed");
        // The person does not hold the request. The same event has the same
        // outcome, and reports nothing new.
        let reported = asked.repeat(&mut owner, "report-request", half.clone());
        assert_eq!(reported.await, "committed");
    }
    let claimed = asked.seen(&owner).await.unwrap();
    assert_eq!(claimed["state"], "claimed", "{claimed}");
    assert_eq!(claimed["claims"], 2, "{claimed}");
    assert_eq!(claimed["milestone"], "half", "{claimed}");
    assert_eq!(claimed["milestoneNumber"], 2, "{claimed}");

    // The sink of the request takes 4,096 bytes.
    let long = json!({"result": "a".repeat(4097)});
    let settled = asked.send(&mut second, "settle-request", long).await;
    assert_eq!(settled, "budget");
    let result = r#"{"answer":"done"}"#;
    let settled = json!({"result": result});
    let settled = asked.send(&mut second, "settle-request", settled).await;
    assert_eq!(settled, "committed");
    let settled = asked.seen(&owner).await.unwrap();
    assert_eq!(settled["state"], "settled", "{settled}");
    assert_eq!(settled["result"], result, "{settled}");
    let canceled = asked.send(&mut owner, "cancel-request", json!({})).await;
    assert_eq!(canceled, "guard");
    // The pattern does not have its answer.
    let removed = asked.send(&mut owner, "remove-request", json!({})).await;
    assert_eq!(removed, "guard");
    drop((owner, other, theirs, private, first, second));

    // Once it has, an agent of the person can remove the request. Another one
    // still learns the outcome of that event.
    let answer = rmp_serde::to_vec_named(&OutboxResponse::Ok(result.into())).unwrap();
    let answer: String = answer.iter().map(|byte| format!("{byte:02x}")).collect();
    let answered = format!(
        "INSERT INTO outbox_responses SELECT idempotency_key,900000,x'{answer}',label FROM outbox;
         UPDATE outbox SET state=3;"
    );
    let mut asked = asked.change(&answered).await;
    let mut first = asked.worker(2, 1, &[]).await;
    let mut second = asked.worker(3, 1, &[]).await;
    let removed = asked.send(&mut first, "remove-request", json!({})).await;
    assert_eq!(removed, "committed");
    let removed = asked.repeat(&mut second, "remove-request", json!({}));
    assert_eq!(removed.await, "committed");
    let owner = asked.worker(1, 1, &[]).await;
    assert_eq!(asked.seen(&first).await, None);
    assert_eq!(asked.seen(&owner).await, None);
    let claimed = asked.send(&mut second, "claim-request", json!({})).await;
    assert_eq!(claimed, "not-found");
    drop((owner, first, second));
    stop(asked.serving).await;
}

/// The run names no ceiling, so what it writes has the limits of what its
/// session may read. A harness that may read only public values then sees the
/// prompt, and neither the state nor the result, also not from a reply.
#[tokio::test]
async fn t_effect_26_a_session_sees_and_does_only_what_its_delegation_covers() {
    let mut asked = Asked::new(&SHOP.replace(", ceiling: []", "")).await;
    let mut public = asked.worker(2, 1, &[]).await;
    let seen = asked.seen(&public).await.unwrap();
    assert_eq!(seen["state"], "waiting", "{seen}");
    assert!(seen.get("readCeiling").is_none(), "{seen}");

    let verbs = Covered::Only(Default::default());
    let scope = Scope {
        verbs,
        ..Scope::ALL
    };
    let (dir, addr) = (asked.dir.path(), asked.serving.addr);
    let mut reader = scoped(dir, addr, 5, 1, Some(&[1]), scope).await;
    let claimed = asked.send(&mut reader, "claim-request", json!({})).await;
    assert_eq!(claimed, "not-found");
    assert_eq!(asked.seen(&reader).await.unwrap()["state"], "waiting");

    // The harness claims the request, and the run reports with its own limits.
    let claimed = asked.send(&mut public, "claim-request", json!({})).await;
    assert_eq!(claimed, "committed");
    let mut run = asked.worker(2, 1, &[1]).await;
    let claimed = asked.send(&mut run, "claim-request", json!({})).await;
    assert_eq!(claimed, "policy");
    let half = json!({"message": "read your mail"});
    let reported = asked.send(&mut run, "report-request", half).await;
    assert_eq!(reported, "committed");
    let mut owner = asked.worker(1, 1, &[]).await;
    let seen = asked.seen(&owner).await.unwrap();
    assert_eq!(seen["milestone"], "read your mail", "{seen}");

    // Neither a step that commits nor one that is refused tells a public
    // session how far the run has come. So it does not see its own milestone
    // either, and cannot remove the request.
    let renewed = asked.send(&mut public, "renew-request", json!({})).await;
    assert_eq!(renewed, "undisclosed");
    let still = json!({"message": "still at work"});
    let reported = asked.send(&mut public, "report-request", still.clone());
    assert_eq!(reported.await, "undisclosed");
    let reported = asked.repeat(&mut owner, "report-request", still).await;
    assert_eq!(reported, "committed");
    let seen = asked.seen(&owner).await.unwrap();
    assert_eq!(seen["milestone"], "still at work", "{seen}");
    let hides_the_run = |seen: Json| {
        let prompt = seen["promptParts"].as_str().unwrap();
        assert!(prompt.contains("Order bread"), "{seen}");
        for hidden in [
            "state",
            "claims",
            "leaseUntilMs",
            "milestone",
            "milestoneNumber",
            "result",
        ] {
            assert!(seen.get(hidden).is_none(), "{hidden}: {seen}");
        }
    };
    hides_the_run(asked.seen(&public).await.unwrap());
    let removed = asked.send(&mut public, "remove-request", json!({})).await;
    assert_eq!(removed, "policy");

    // The same holds for a session of Ada herself that reads only public
    // values.
    let only_public = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (dir, addr) = (asked.dir.path(), asked.serving.addr);
    let mut herself = scoped(dir, addr, 1, 1, Some(&[]), only_public).await;
    hides_the_run(asked.seen(&herself).await.unwrap());
    let removed = asked.send(&mut herself, "remove-request", json!({})).await;
    assert_eq!(removed, "policy");
    drop(herself);
    drop((owner, run, public, reader));

    // This also holds after another harness has taken the request over, which
    // it could do only because the first run did not settle.
    let ended = "UPDATE outbox_leases SET until_ms=0";
    let mut asked = asked.change(ended).await;
    let mut public = asked.worker(3, 1, &[]).await;
    let mut owner = asked.worker(1, 1, &[]).await;
    let mut run = asked.worker(3, 1, &[1]).await;
    let claimed = asked.send(&mut public, "claim-request", json!({})).await;
    assert_eq!(claimed, "undisclosed");
    let claimed = asked.repeat(&mut owner, "claim-request", json!({})).await;
    assert_eq!(claimed, "committed");
    hides_the_run(asked.seen(&public).await.unwrap());
    let result = json!({"result": "\"for me\""});
    let settled = asked.send(&mut run, "settle-request", result).await;
    assert_eq!(settled, "committed");
    let renewed = asked.send(&mut public, "renew-request", json!({})).await;
    assert_eq!(renewed, "undisclosed");
    let mut other = asked.worker(2, 1, &[]).await;
    let renewed = asked.repeat(&mut other, "renew-request", json!({})).await;
    assert_eq!(renewed, "undisclosed");
    let renewed = asked.repeat(&mut owner, "renew-request", json!({})).await;
    assert_eq!(renewed, "guard");
    hides_the_run(asked.seen(&public).await.unwrap());
    let seen = asked.seen(&owner).await.unwrap();
    assert_eq!(seen["result"], "\"for me\"", "{seen}");
    drop((owner, run, public, other));
    stop(asked.serving).await;
}

/// Not everybody can read this space. A harness then reads for the person and
/// writes through a session with a public bound, which is told nothing about
/// the request (IDENT-17).
#[tokio::test]
async fn t_ident_8_a_public_session_answers_a_request_that_it_cannot_see() {
    let mut asked = Asked::in_space(SHOP, false).await;
    let view = at(
        &asked.requests,
        Entity::SpaceInstance,
        vec!["requests".into()],
    )
    .unwrap();
    let mut public = asked.worker(2, 1, &[]).await;
    let hidden = public.read_named(&view, Read::default()).await;
    assert!(hidden.is_err(), "{hidden:?}");
    drop(public);

    // The reading session looks up what the writing one is not told.
    let (dir, addr) = (asked.dir.path(), asked.serving.addr);
    let mut worker = writes_openly(dir, addr, 2, 1).await;
    let claimed = asked.send(&mut worker, "claim-request", json!({})).await;
    assert_eq!(claimed, "committed");
    let seen = asked.seen(&worker).await.unwrap();
    assert_eq!(seen["state"], "claimed", "{seen}");

    // The sink takes 4,096 bytes, which the writing session may not know.
    let long = json!({"result": "a".repeat(4097)});
    let settled = asked.send(&mut worker, "settle-request", long).await;
    assert_eq!(settled, "not-found");
    let result = r#"{"answer":"done"}"#;
    let settled = json!({"result": result});
    let settled = asked.send(&mut worker, "settle-request", settled).await;
    assert_eq!(settled, "committed");
    let seen = asked.seen(&worker).await.unwrap();
    assert_eq!(seen["result"], result, "{seen}");
    drop(worker);
    stop(asked.serving).await;
}

/// The first of a cancellation and a result to commit stands. An agent that
/// acts for the person may cancel too.
#[tokio::test]
async fn t_effect_27_a_canceled_request_takes_no_result() {
    let mut asked = Asked::new(SHOP).await;
    let owner = asked.worker(1, 1, &[]).await;
    let mut worker = asked.worker(2, 1, &[]).await;
    let mut agent = asked.worker(3, 1, &[]).await;
    let claimed = asked.send(&mut worker, "claim-request", json!({})).await;
    assert_eq!(claimed, "committed");
    let canceled = asked.send(&mut agent, "cancel-request", json!({})).await;
    assert_eq!(canceled, "committed");
    let result = json!({"result": "\"late\""});
    let settled = asked.send(&mut worker, "settle-request", result).await;
    assert_eq!(settled, "guard");
    let claimed = asked.send(&mut worker, "claim-request", json!({})).await;
    assert_eq!(claimed, "guard");
    let canceled = asked.seen(&owner).await.unwrap();
    assert_eq!(canceled["state"], "canceled", "{canceled}");
    drop((owner, worker, agent));

    // No message carries a text of this length. The rest of the row stays.
    let long = "UPDATE outbox SET payload=CAST(char(1)||hex(zeroblob(524289)) AS BLOB)";
    let asked = asked.change(long).await;
    let owner = asked.worker(1, 1, &[]).await;
    let seen = asked.seen(&owner).await.unwrap();
    assert_eq!(seen["state"], "canceled", "{seen}");
    assert!(seen.get("promptParts").is_none());
    drop(owner);
    stop(asked.serving).await;
}
