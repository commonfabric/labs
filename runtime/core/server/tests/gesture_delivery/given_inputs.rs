//! Presses in an instance that got values for its inputs when it was made.

use super::*;
use commonfabric_core_abi::space::arguments;
use commonfabric_core_exec::space_instance::SpaceVerbId;
use commonfabric_core_server::{
    protocol::{ClientMessage, EventMessage, ServerMessage, Shown},
    resolve::space_instance,
};
use commonfabric_core_store::{
    binding::Store,
    schema::{Value as Stored, outcome::Disposition},
};
use futures_util::SinkExt;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_tungstenite::tungstenite::Message;

const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface State {
  value: Default<number, 0>; step?: number; times: Default<number, 1>;
  note?: NOTE; mine: PerUser<Default<number, 0>>;
}
const more = handler<void, State>((_, s) => { s.value = s.value + (s.step ?? 0) * s.times; });
const take = handler<void, State>((_, s) => { s.mine = s.mine + s.times; });
const add = handler<{ by: number }, State>(({ by }, s) => { s.mine = s.mine + by; });
export default pattern((s: PatternState<State>) => {
  const adds = add(s);
  return { [UI]: <main>SHOWN</main> };
});"#;

/// What the page shows of the values of the instance.
const SHARED: &str = "<button onClick={more(s)}>More</button><b>{s.value}</b>";

/// What the page shows of the values of each person.
const OWN: &str = r#"<button onClick={take(s)}>Take</button>
<button onClick={() => adds({ by: s.times })}>Add</button><b>{s.mine}</b>"#;

/// A text that only the first person may read.
const PRIVATE: &str = "Confidential<string, Owner>";

/// An instance whose page some people have open.
pub(super) struct Made {
    pub(super) app: Harness,
    plan: CompiledPlan,
    space: [u8; 32],
    instance: [u8; 32],
}

impl Made {
    /// Makes the instance with the values in `given`. Its page shows `shown`,
    /// and its input `note` has the type `note`.
    async fn with(shown: &str, note: &str, given: &[(&str, Stored)]) -> Self {
        let owner = format!("{:?}", socket::key(1).did().to_string());
        let source = PAGE
            .replace("SHOWN", shown)
            .replace("NOTE", note)
            .replace("OWNER", &owner);
        Self::of(&source, given).await
    }

    /// Makes an instance of the pattern in `source` with the values in `given`.
    /// Two people open its page.
    pub(super) async fn of(source: &str, given: &[(&str, Stored)]) -> Self {
        Self::shown_to(&[1, 2], source, given).await
    }

    /// Makes an instance whose page only the given people open.
    pub(super) async fn shown_to(people: &[u8], source: &str, given: &[(&str, Stored)]) -> Self {
        Self::beside(tempfile::tempdir().unwrap(), people, source, given).await
    }

    /// Makes an instance in a deployment whose other spaces are in `dir`.
    pub(super) async fn beside(
        dir: tempfile::TempDir,
        people: &[u8],
        source: &str,
        given: &[(&str, Stored)],
    ) -> Self {
        let plan = compile(source);
        install_source(dir.path(), source, &plan);
        installed::writer(dir.path(), gesture::SPACE, 2);
        let store = Store::open(installed::path(dir.path(), gesture::SPACE)).unwrap();
        let space = *space_instance(&store).unwrap().as_bytes();
        drop(store);
        let mut made = Self {
            app: Harness::start(dir, plan.clone(), &[]).await,
            plan,
            space,
            instance: [0; 32],
        };
        let inputs = given.iter();
        let inputs = inputs.map(|(name, value)| (made.input(name), value.clone()));
        let lineage = decode_executable(&made.plan.plan_bytes).unwrap();
        let arguments = [
            (1, Stored::Bytes(lineage.header.lineage.0.to_vec())),
            (2, Stored::Record(inputs.collect())),
            (3, Stored::Bool(false)),
        ];
        let result = made.call(SpaceVerbId::Instantiate, arguments).await;
        let Stored::Bytes(instance) = result else {
            panic!("{result:?}")
        };
        made.instance = instance.as_slice().try_into().unwrap();
        let view = made.plan.updated_lock.views.active[&format!("{}.[UI]", made.plan.root)];
        let page = ("made".into(), (made.instance, view));
        made.app.providers.extend([page]);
        for &person in people {
            made.app.watch_provider("made", person).await;
        }
        made
    }

    fn input(&self, name: &str) -> u32 {
        let name = format!("input:{}.{name}", self.plan.root);
        self.plan.updated_lock.exports.active[&name]
    }

    /// Gives an input another value.
    async fn give(&mut self, name: &str, value: Stored) {
        let arguments = [
            (1, Stored::Bytes(self.instance.to_vec())),
            (2, Stored::Int(self.input(name).into())),
            (3, value),
        ];
        self.call(SpaceVerbId::Bind, arguments).await;
    }

    /// Calls a verb of the space as its owner.
    async fn call(&mut self, verb: SpaceVerbId, values: [(u32, Stored); 3]) -> Stored {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let event = ClientMessage::Event(EventMessage {
            space: installed::id(gesture::SPACE).to_vec(),
            instance: self.space.to_vec(),
            handler: verb as u32,
            client_event_id: now.as_nanos().to_le_bytes().repeat(2),
            plan: None,
            created_at_ms: now.as_millis() as f64,
            arguments: arguments(&values.into()).unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        });
        let url = format!("ws://{}/ws", self.app.addr);
        let mut owner = socket::authenticate_url(url, 1).await;
        let event = Message::Binary(event.encode().unwrap().into());
        owner.send(event).await.unwrap();
        let ServerMessage::Frame(frame) = socket::receive(&mut owner).await else {
            panic!("Expected a frame")
        };
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("{frame:?}")
        };
        match &receipt.disposition {
            Disposition::Committed {
                result: Shown::Value(value),
                ..
            } => value.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// What the page of a person shows before and after the answer to a press.
    pub(super) async fn press(&mut self, person: usize, button: &str) -> [String; 2] {
        let submitted = self.app.submit(person, click(button));
        let before = self.app.view(person).one("b").text.clone();
        let answer = self.app.settle(submitted).await;
        // A press that changes only the tab can have no answer of its own.
        let done = matches!(answer.outcome, None | Some(Outcome::Committed { .. }));
        assert!(done, "{button}: {:?}", answer.outcome);
        [before, self.app.view(person).one("b").text.clone()]
    }
}

pub(super) fn number(value: f64) -> Stored {
    Stored::Number(value.to_bits())
}

fn secret() -> Stored {
    Stored::text(&"a secret".into())
}

#[tokio::test]
async fn a_press_shows_at_once_what_it_makes_of_the_given_values() {
    let given = [("value", 2.0), ("step", 3.0), ("times", 2.0)];
    let given = given.map(|(name, value)| (name, number(value)));
    let mut made = Made::with(SHARED, "string", &given).await;
    assert_eq!(made.app.view(0).one("b").text, "2");
    assert_eq!(made.press(0, "More").await, ["8", "8"]);
    // From here on the instance has a value of its own.
    assert_eq!(made.press(1, "More").await, ["14", "14"]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_press_uses_the_value_that_an_input_got_last() {
    let given = [("value", number(2.0)), ("step", number(3.0))];
    let mut made = Made::with(SHARED, "string", &given).await;
    made.give("step", number(4.0)).await;
    made.give("value", number(20.0)).await;
    for person in [0, 1] {
        made.app.shows(person, "20").await;
    }
    assert_eq!(made.press(0, "More").await, ["24", "24"]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_given_value_stays_with_the_person_who_may_read_it() {
    let given = [("step", number(1.0)), ("note", secret())];
    let mut made = Made::with(SHARED, PRIVATE, &given).await;
    assert_eq!(made.press(0, "More").await, ["1", "1"]);
    // The page of the other person has to wait for the server.
    assert_eq!(made.press(1, "More").await, ["1", "2"]);
    assert!(made.app.received(0, "a secret") && !made.app.received(1, "a secret"));
    made.app.shutdown().await;
}

/// The browser knows the default of an input, and not that the instance has
/// another value.
#[tokio::test]
async fn a_page_without_a_given_value_does_not_use_the_default_in_its_place() {
    let given = [("mine", number(2.0)), ("times", number(5.0))];
    let given = [&given[..], &[("note", secret())]].concat();
    let mut made = Made::with(OWN, PRIVATE, &given).await;
    assert_eq!(made.press(0, "Take").await, ["7", "7"]);
    assert_eq!(made.press(0, "Add").await, ["12", "12"]);
    assert_eq!(made.press(1, "Take").await, ["2", "7"]);
    assert_eq!(made.press(1, "Add").await, ["7", "12"]);
    made.app.shutdown().await;
}
