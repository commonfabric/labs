//! What a person can read and do with a pattern is the same from its own page,
//! from an instance beside it, from another space and from another server.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "support/cluster.rs"]
mod cluster;
#[allow(dead_code)]
#[path = "support/host.rs"]
mod host;
#[allow(clippy::module_inception)]
#[path = "support/places.rs"]
mod places;

use commonfabric_core_ir::plan::UnavailableReason;
use commonfabric_core_server::protocol::ReasonClass;
use places::*;
use serde_json::json;

const BOARD: &str = r#"
import { type Confidential, type Default, handler, pattern, type PatternState,
  type RequiresOwner, UI, type Verb } from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type State = {
  total: Default<number, 0>;
  notes: Default<{ text: string }[], []>;
  secret: Confidential<Default<string, "for the owner">, Own>;
};
const add = handler<{ by: number }, State>(({ by }, s) => {
  if (by === 13) throw new Error("Thirteen is not allowed.");
  s.total = s.total + by;
});
type Note = { text: string; bold?: boolean };
const write = handler<{ notes: Note[] }, State>(({ notes }, s) => {
  for (const { text, bold } of notes) {
    s.notes.push({ text: bold === true ? `**${text}**` : text });
  }
});
const reset = handler<RequiresOwner<void>, State>((_, s) => {
  s.total = 100;
});
type Output = {
  total: number;
  notes: string[];
  secret: Confidential<string, Own>;
  add: Verb<{ by: number }>;
  write: Verb<{ notes: Note[] }>;
  reset: Verb<void>;
};
export const Board = pattern<State, Output>((s: PatternState<State>) => ({
  total: s.total,
  notes: s.notes.map((row) => row.text),
  secret: s.secret,
  add: add(s),
  write: write(s),
  reset: reset(s),
  [UI]: <ul>{s.notes.map((row) => <li>{row.text}</li>)}</ul>,
}));
"#;

/// What a page shows in place of a page that it cannot draw.
const NOT_DRAWN: &str = "This item is not available.";

/// What `TwoServers` answers to every call until a call reaches another server.
fn far_call(step: Step) -> Step {
    step.except(TwoServers, Refused(ReasonClass::NotFound), "9.7")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verb_answers_alike_in_every_place() {
    let by = |by: u32| json!({ "by": by });
    let beside = |step: Step, plan| step.except(OneSpace, Refused(ReasonClass::Policy), plan);
    let steps = [
        read(Reader, "total", json!(0)),
        far_call(call(Writer, "add", by(2))),
        read(Reader, "total", json!(2)).while_away(
            UnavailableReason::Syncing,
            Refused(ReasonClass::NotFound),
            "1.5",
        ),
        // An instance beside the pattern refuses the call of an agent.
        beside(far_call(call(Agent, "add", by(3))), "5.4a"),
        read(Agent, "total", json!(5)),
        // It also hides why the called handler failed.
        beside(
            far_call(call(Writer, "add", by(13)).refused(ReasonClass::Handler)),
            "1.3",
        ),
        // A person who may only read does not learn whether the verb exists.
        call(Reader, "add", by(1)).refused(ReasonClass::NotFound),
        far_call(call(Writer, "reset", json!({})).refused(ReasonClass::Policy)),
        read(Writer, "total", json!(5)),
        far_call(call(Owner, "reset", json!({}))),
        read(Writer, "total", json!(100)),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_reads_alike_in_every_place() {
    let more = json!({ "notes": [{ "text": "two", "bold": true }, { "text": "three" }] });
    let steps = [
        read(Owner, "secret", json!("for the owner")),
        // From its own page a person opens the output itself, so all of the view
        // is withheld.
        read(Writer, "secret", json!(null))
            .missing(UnavailableReason::Refused)
            .except(Alone, Refused(ReasonClass::NotFound), "1.6"),
        far_call(call(
            Writer,
            "write",
            json!({ "notes": [{ "text": "one" }] }),
        )),
        far_call(call(Agent, "write", more)).except(OneSpace, Refused(ReasonClass::Policy), "5.4a"),
        read(Reader, "notes", json!(["one", "**two**", "three"])).except(
            TwoServers,
            Missing(UnavailableReason::Refused),
            "9.8",
        ),
        look(Reader, "**two**")
            .except(TwoSpaces, Shown(NOT_DRAWN.into()), "12.3")
            .except(TwoServers, Shown(NOT_DRAWN.into()), "12.6"),
    ];
    let outputs = [("secret", "string"), ("notes", "string[]")];
    places(BOARD, &outputs, &steps).await;
}

/// The rule reads the pattern and stores each new total. It runs as the person
/// who created its instance.
///
/// In another space, labs#11112 wakes the rule. Its write is still refused: what it
/// read is limited to the readers of the other space, and a field without
/// declared readers counts as public. Change 2.5, which needs 2.3a, lets it store
/// the total, because both spaces have the same readers. A rule does not read
/// another server at all before change 9.8.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_runs_alike_in_every_place() {
    let by = |by: u32| json!({ "by": by });
    let gaps = |step: Step| {
        step.except(OneSpace, Shown(json!(null)), "9.12")
            .except(
                TwoSpaces,
                Refused(ReasonClass::Policy),
                "labs#11112 and 2.5",
            )
            .except(TwoServers, Shown(json!(null)), "9.8 and 9.9")
    };
    let steps = [
        gaps(wakes(Writer, "add", by(2), "total", json!(2))),
        gaps(wakes(Writer, "add", by(3), "total", json!(5)).while_open()),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}
