//! A space shows each person the requests that they made, and takes the steps
//! of a harness that acts for them (EFFECT-84, EFFECT-85).

use super::stock::{
    Deployment, address, call, connect, installed, instantiate, make_home, request_queue::*,
    scoped, serve_work,
};
use commonfabric_core_client::{Address, Client, Entity, Read, at};
use commonfabric_core_identity::{Covered, Scope};
use commonfabric_core_server::directory::CreationPolicy;
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    members::{Role, Subject},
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
    serving: Deployment,
    requests: Address,
    /// The request in the form of an argument.
    id: String,
    next: u8,
}

impl Asked {
    async fn new(source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("public")).unwrap();
        let (plan, lineage) = install_work(root, source);
        let queue = install_queue(root);
        home(root);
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
        store.write(|w| w.open_lease(id)).unwrap();
        let other = Subject::Principal(PrincipalId(installed::id(4)));
        store.set_member(other, Some(Role::Writer)).unwrap();
        drop(store);
        let policy = CreationPolicy::default();
        let serving = serve_work(root, &plan, queue, &[], policy).await;
        Self {
            requests: address(serving.addr, queue, "requests"),
            serving,
            dir,
            id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
            next: 50,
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

    async fn send(&mut self, client: &mut Client, verb: &str, args: Json) -> bool {
        self.next += 1;
        let mut named = json!({"requestId": self.id});
        named
            .as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        let verb = at(&self.requests, Entity::SpaceInstance, vec![verb.into()]);
        let reply = call(client, verb.unwrap(), named, self.next).await;
        let status = reply["status"].as_str().unwrap();
        assert!(
            ["committed", "refused", "rejected"].contains(&status),
            "{reply}"
        );
        status == "committed"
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
    make_home(&mut other).await;
    let mut theirs = asked.worker(2, 4, &[]).await;
    for client in [&mut other, &mut theirs] {
        assert_eq!(asked.seen(client).await, None);
        for verb in ["claim-request", "cancel-request", "remove-request"] {
            assert!(!asked.send(client, verb, json!({})).await, "{verb}");
        }
    }

    // The pattern declared the answer public, so a harness that may read the
    // person's own values writes nothing.
    let mut private = asked.worker(5, 1, &[1]).await;
    assert!(!asked.send(&mut private, "claim-request", json!({})).await);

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
    drop((owner, other, theirs, private, first, second));
    stop(asked.serving).await;
}

/// The answer is only for the person, so a harness that may read only public
/// values sees the prompt, and neither the state nor the result.
#[tokio::test]
async fn t_effect_26_a_session_sees_and_does_only_what_its_delegation_covers() {
    let person = key(1).did().to_string();
    let answer = format!(
        r#"agent<MaxConfidentiality<{{ answer: string }}, readonly [
            {{ type: "https://commonfabric.org/cfc/atom/User"; subject: "{person}" }}]>>"#
    );
    let source = SHOP
        .replace("agent<{ answer: string }>", &answer)
        .replace(", ceiling: []", "");
    let mut asked = Asked::new(&source).await;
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
    let (dir, addr) = (asked.dir.path(), asked.serving.addr);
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
    drop((owner, private, public, reader));
    stop(asked.serving).await;
}

/// The first of a cancellation and a result to commit stands.
#[tokio::test]
async fn t_effect_27_a_canceled_request_takes_no_result() {
    let mut asked = Asked::new(SHOP).await;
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
    stop(asked.serving).await;
}
