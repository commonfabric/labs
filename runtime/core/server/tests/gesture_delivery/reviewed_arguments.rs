//! A reviewed press acts on the values that its page had, also on those that
//! the control does not show.

use super::*;
use commonfabric_core_abi::space::{Nonce, Review, TemplateReview};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::SignedGesture;
use commonfabric_core_server::protocol::Positions;
use futures_util::{SinkExt, StreamExt};
use socket::{hex, key};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_tungstenite::tungstenite::Message;

/// `Send` shows the name of an order and sends other fields of it as well. The
/// buttons beside it change one field each, and `note` is not sent.
const ORDERS: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI,
} from "@commonfabric/pattern-language";
type Size = "small" | "large";
interface Order {
  name: string;
  code: string;
  count: number;
  paid: boolean;
  size: Size;
  gift?: string;
  note: string;
}
interface State {
  orders: Default<Order[], []>;
  sent: TrustedActionWrite<Default<string, "">, typeof send, "Send", "Orders">;
}
type Orders = Pick<State, "orders">;
const add = handler<void, Orders>((_, s) => {
  s.orders.push({ name: "Tea", code: "one", count: 1.5, paid: true, size: "large", note: "old" });
});
const recode = handler<{ order: Order; code: string }, Orders>(({ order, code }) => {
  order.code = code;
});
const recount = handler<{ order: Order }, Orders>(({ order }) => { order.count = 2; });
const wrap = handler<{ order: Order }, Orders>(({ order }) => { order.gift = "ribbon"; });
const unwrap = handler<{ order: Order }, Orders>(({ order }) => { order.gift = undefined; });
const unpay = handler<{ order: Order }, Orders>(({ order }) => { order.paid = false; });
const resize = handler<{ order: Order }, Orders>(({ order }) => { order.size = "small"; });
const annotate = handler<{ order: Order }, Orders>(({ order }) => { order.note = "new"; });
const send = handler<
  { order: Order; code: string; count: number; paid: boolean; size: Size; gift?: string },
  State
>(({ order, code, count, paid, size, gift }, s) => {
  s.sent = `${order.name} ${code} ${count} ${paid} ${size} ${gift ?? "plain"}`;
});
export default pattern((s: PatternState<State>) => {
  const recoded = recode(s);
  const recounted = recount(s);
  const wrapped = wrap(s);
  const unwrapped = unwrap(s);
  const unpaid = unpay(s);
  const resized = resize(s);
  const annotated = annotate(s);
  const post = send(s);
  return { sent: s.sent, [UI]: <main>
    <button onClick={add(s)}>Add</button>
    {s.orders.map((order) => <div>
      <p>{order.name}</p>
      <button onClick={() => recoded({ order, code: "two" })}>Recode</button>
      <button onClick={() => recoded({ order, code: "one" })}>Restore</button>
      <button onClick={() => recounted({ order })}>Recount</button>
      <button onClick={() => wrapped({ order })}>Wrap</button>
      <button onClick={() => unwrapped({ order })}>Unwrap</button>
      <button onClick={() => unpaid({ order })}>Unpay</button>
      <button onClick={() => resized({ order })}>Resize</button>
      <button onClick={() => annotated({ order })}>Annotate</button>
      <button data-ui-pattern="Orders" data-ui-event-integrity="Orders" data-ui-action="Send"
        discloses={[order.name]}
        onClick={() => post({ order, code: order.code, count: order.count, paid: order.paid, size: order.size, gift: order.gift })}>Send</button>
    </div>)}
    <b>{s.sent}</b>
  </main> };
});"#;

/// The person who presses `Send`, and another who changes the order. A signer
/// has the number of its viewer plus one.
const SENDER: usize = 0;
const OTHER: usize = 1;

/// A press that has not reached the server.
struct Press {
    submission: Submission,
    review: serde_json::Value,
    positions: Positions,
}

impl Press {
    fn new(app: &mut Harness) -> Self {
        let submission = app.submit(SENDER, click("Send"));
        let (review, positions, _) = app.review(SENDER).expect("a mounted review");
        Self {
            submission,
            review,
            positions,
        }
    }

    /// Signs the press for the page on which the person made it, and returns
    /// the server's answer.
    async fn arrive(self, app: &mut Harness) -> Outcome {
        self.sign(app, json!({})).await
    }

    async fn sign(mut self, app: &mut Harness, inputs: serde_json::Value) -> Outcome {
        let id = |bytes: &[u8]| <[u8; 32]>::try_from(bytes).unwrap();
        let event = self.submission.event.as_mut().expect("an event");
        let instance = id(&event.instance);
        let owning_row = event.owning_row.as_deref().map(id).unwrap_or(instance);
        let template_hash = self.review["templateHash"].as_str().unwrap();
        let node = self.review["node"].as_u64().unwrap();
        let request = Review {
            request_id: 5,
            space_id: id(&event.space),
            verb_id: event.handler,
        };
        let request = request.encode_template(
            instance,
            TemplateReview {
                owning_row,
                template_hash: id(&hex::decode(template_hash).unwrap()),
                action_node: node.try_into().unwrap(),
                positions: self.positions,
            },
        );
        let (_, _, socket) = app.review(SENDER).unwrap();
        let request = Message::Binary(request.unwrap().into());
        socket.send(request).await.unwrap();
        let reply = socket.next().await.unwrap().unwrap().into_data();
        let nonce = Nonce::decode(&reply).expect("a nonce").nonce;

        let mut positions = json!({ "space": self.positions.space });
        if let Some(user) = self.positions.user {
            positions["user"] = json!(user);
        }
        let disclosed = self.review["disclosed"].as_object().unwrap();
        let disclosed: Vec<_> = disclosed.iter().collect();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let payload = json!({
            "plan_hash": hex(&event.plan.unwrap()),
            "template_hash": template_hash,
            "action_node": node.to_string(),
            "instance": hex(&instance),
            "owning_row": hex(&owning_row),
            "positions": positions,
            "disclosed_digest": hex(&content_hash(&serde_json::to_vec(&disclosed).unwrap())),
            "user_inputs": inputs,
            "nonce": hex(&nonce),
            "gesture_time": now.as_millis() as u64,
        })
        .to_string();
        let key = key(SENDER as u8 + 1);
        let signature = key.try_sign(&SignedGesture::to_be_signed(&payload));
        let signed = SignedGesture {
            payload,
            key: key.public_key().to_vec(),
            signature: signature.unwrap().to_vec(),
        };
        event.evidence = Some(signed.encode_evidence());
        app.settle(self.submission)
            .await
            .outcome
            .expect("an answer")
    }
}

/// Opens a page for each person, with one order in the list.
async fn orders() -> Harness {
    let mut app = Harness::install(compile(ORDERS), &[1, 2]).await;
    change(&mut app, "Add").await;
    app
}

async fn change(app: &mut Harness, button: &str) {
    let answer = app.fire(OTHER, click(button)).await;
    let committed = matches!(answer.outcome, Some(Outcome::Committed { .. }));
    assert!(committed, "{button}: {:?}", answer.outcome);
}

/// What the last press sent, which both people see.
fn sent(app: &Harness) -> &str {
    let text = &app.view(SENDER).one("b").text;
    assert_eq!(*text, app.view(OTHER).one("b").text);
    text
}

async fn is_refused(app: &mut Harness, press: Press, name: &str) {
    let before = sent(app).to_owned();
    let outcome = press.arrive(app).await;
    let Outcome::Refused { reason } = &outcome else {
        panic!("{name}: {outcome:?}");
    };
    assert_eq!(reason.class(), ReasonClass::Evidence, "{name}");
    assert_eq!(sent(app), before, "{name}");
}

async fn sends(app: &mut Harness, press: Press, text: &str) {
    let outcome = press.arrive(app).await;
    let committed = matches!(outcome, Outcome::Committed { .. });
    assert!(committed, "{text}: {outcome:?}");
    assert_eq!(sent(app), text);
}

/// A reviewed press names stored rows only, so it states no earlier event.
#[tokio::test]
async fn a_reviewed_press_that_states_a_dependency_is_refused() {
    let mut app = orders().await;
    let changed = app.fire(SENDER, click("Recode")).await;
    let earlier = changed.submission.event.unwrap().client_event_id;
    for dependency in [earlier, vec![7; 32]] {
        let mut press = Press::new(&mut app);
        press.submission.event.as_mut().unwrap().dependencies = vec![dependency];
        let outcome = press.arrive(&mut app).await;
        let reason = Reason::new(ReasonClass::Invalid);
        assert_eq!(outcome, Outcome::Refused { reason });
        assert_eq!(sent(&app), "");
    }
    let press = Press::new(&mut app);
    sends(&mut app, press, "Tea two 1.5 true large plain").await;
    app.shutdown().await;
}

#[tokio::test]
async fn a_reviewed_press_sends_exactly_the_place_the_person_signed() {
    use commonfabric_core_store::schema::Value;
    let source = r#"
import {type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI} from "@commonfabric/pattern-language";
type State = { sent: TrustedActionWrite<Default<string, "">, typeof send, "Send", "Card"> };
const send = handler<{ fractionX?: number }, State>((e, s) => {
  s.sent = e.fractionX === undefined ? "keyboard" : `at ${e.fractionX}`;
});
export default pattern((s: PatternState<State>) => ({
  sent: s.sent,
  [UI]: <main>
    <button data-ui-pattern="Card" data-ui-event-integrity="Card" data-ui-action="Send"
      onClick={send(s)}>Send</button>
    <b>{s.sent}</b>
  </main>
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let press = Press::new(&mut app);
    sends(&mut app, press, "keyboard").await;
    let pointed = |app: &mut Harness, fraction: f64| {
        let mut press = Press::new(app);
        let fields = [(0, Value::Number(fraction.to_bits()))].into();
        press.submission.event.as_mut().unwrap().arguments =
            commonfabric_core_abi::space::arguments(&fields).unwrap();
        press
    };
    let signed = json!({"fractionX":"0.25"});
    for (pointer, inputs) in [
        (None, signed.clone()),
        (Some(0.25), json!({})),
        (Some(0.25), json!({"fractionX":"0.5"})),
        (Some(-0.0), json!({"fractionX":"0"})),
        (Some(1.25), json!({"fractionX":"1.25"})),
    ] {
        let press = if let Some(value) = pointer {
            pointed(&mut app, value)
        } else {
            Press::new(&mut app)
        };
        let outcome = press.sign(&mut app, inputs).await;
        let Outcome::Refused { reason } = &outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(reason.class(), ReasonClass::Evidence);
        assert_eq!(sent(&app), "keyboard");
    }
    let outcome = pointed(&mut app, 0.25).sign(&mut app, signed).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    assert_eq!(sent(&app), "at 0.25");
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_is_refused_if_a_value_that_it_sends_has_changed() {
    let mut app = orders().await;
    for (button, text) in [
        ("Recode", "Tea two 1.5 true large plain"),
        ("Recount", "Tea two 2 true large plain"),
        ("Unpay", "Tea two 2 false large plain"),
        ("Resize", "Tea two 2 false small plain"),
        ("Wrap", "Tea two 2 false small ribbon"),
        ("Unwrap", "Tea two 2 false small plain"),
    ] {
        let press = Press::new(&mut app);
        change(&mut app, button).await;
        is_refused(&mut app, press, button).await;

        // The page has the new value, so the next press sends that.
        let press = Press::new(&mut app);
        sends(&mut app, press, text).await;
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_is_refused_if_it_does_not_say_what_it_sends() {
    let mut app = orders().await;
    let mut press = Press::new(&mut app);
    // A record without fields.
    press.submission.event.as_mut().unwrap().arguments = vec![0; 4];
    is_refused(&mut app, press, "no arguments").await;
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_counts_if_the_values_that_it_sends_are_the_same() {
    let mut app = orders().await;
    let cases: [&[&str]; 3] = [&[], &["Annotate"], &["Recode", "Restore"]];
    for changes in cases {
        let press = Press::new(&mut app);
        for button in changes {
            change(&mut app, button).await;
        }
        sends(&mut app, press, "Tea one 1.5 true large plain").await;
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_sends_an_optional_value_that_is_missing_or_present() {
    let mut app = orders().await;
    let press = Press::new(&mut app);
    sends(&mut app, press, "Tea one 1.5 true large plain").await;
    change(&mut app, "Wrap").await;
    let press = Press::new(&mut app);
    sends(&mut app, press, "Tea one 1.5 true large ribbon").await;
    app.shutdown().await;
}

/// `Send` sends the code of an order, and its handler looks for a tag with this name.
const TAGS: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "SENDER" }];
interface Order { name: string; code: CODE }
interface Tag { name: COLUMN }
interface State {
  orders: Default<Order[], []>;
  tags: Default<Tag[], []>;
  sent: TrustedActionWrite<Default<string, "">, typeof send, "Send", "Orders">;
}
const add = handler<void, Pick<State, "orders" | "tags">>((_, s) => {
  s.orders.push({ name: "Tea", code: "one" });
  s.tags.push({ name: "one" });
});
const send = handler<{ code: string }, State>(({ code }, s) => {
  s.sent = s.tags.find((tag) => tag.name === code) === undefined ? "none" : "found";
});
export default pattern((s: PatternState<State>) => {
  const post = send(s);
  return { sent: s.sent, [UI]: <main>
    <button onClick={add(s)}>Add</button>
    {s.orders.map((order) => <div>
      <p>{order.name}</p>
      <button data-ui-pattern="Orders" data-ui-event-integrity="Orders" data-ui-action="Send"
        discloses={[order.name]} onClick={() => post({ code: order.code })}>Send</button>
    </div>)}
    <b>{s.sent}</b>
  </main> };
});"#;

/// LABEL-117: a value beside `null` lies in a union and keeps its own label there. A
/// lookup by a private value does not tell everybody whether it found a row.
#[tokio::test]
async fn a_press_with_a_private_value_tells_nobody_whether_a_row_has_it() {
    for column in ["string", "string | null"] {
        for (code, expected) in [("string", "found"), ("Confidential<string, Own>", "")] {
            let sender = key(SENDER as u8 + 1).did().to_string();
            let source = TAGS.replace("SENDER", &sender);
            let source = source.replace("CODE", code).replace("COLUMN", column);
            let mut app = Harness::install(compile(&source), &[1]).await;
            let added = app.fire(SENDER, click("Add")).await.outcome;
            assert!(
                matches!(added, Some(Outcome::Committed { .. })),
                "{added:?}"
            );
            let press = Press::new(&mut app);
            let outcome = press.arrive(&mut app).await;
            let committed = matches!(outcome, Outcome::Committed { .. });
            let sent = &app.view(SENDER).one("b").text;
            assert_eq!(
                (committed, sent.as_str()),
                (!expected.is_empty(), expected),
                "{code} in {column}: {outcome:?}"
            );
            app.shutdown().await;
        }
    }
}
