//! What a person can read and do with a pattern is the same from its own page,
//! from an instance beside it, from another space, from another
//! node of one deployment and from another server.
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

use commonfabric_core_exec::space_instance::Role;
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
const NOT_DRAWN: &str = "This page does not exist, or you cannot open it.";

/// The other server cannot use the session opened on the page's server.
fn scalar(person: Person, output: &'static str, value: serde_json::Value) -> Step {
    read(person, output, value).except(TwoServers, Refused(ReasonClass::NotFound), "9.6")
}

/// A call cannot leave the node that holds the page.
fn far_call(step: Step) -> Step {
    step.except(TwoNodes, Refused(ReasonClass::NotFound), "9.7")
        .except(TwoServers, Refused(ReasonClass::NotFound), "9.7")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verb_answers_alike_in_every_place() {
    let by = |by: u32| json!({ "by": by });
    let steps = [
        scalar(Reader, "total", json!(0)),
        far_call(call(Writer, "add", by(2))),
        scalar(Reader, "total", json!(2)).while_away(
            UnavailableReason::Syncing,
            Refused(ReasonClass::NotFound),
            "1.5",
        ),
        far_call(call(Agent, "add", by(3))),
        scalar(Agent, "total", json!(5)),
        far_call(call(Writer, "add", by(13)).refused(ReasonClass::Handler)),
        far_call(call(Reader, "write", json!({"notes": []}))),
        far_call(call(Reader, "add", by(1)).refused(ReasonClass::Role(Role::Writer))),
        far_call(call(Writer, "reset", json!({})).refused(ReasonClass::Role(Role::Owner))),
        scalar(Writer, "total", json!(5)),
        far_call(call(Owner, "reset", json!({}))),
        scalar(Writer, "total", json!(100)),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reference_argument_names_the_same_instance_in_every_place() {
    let source = r#"
import {handler,pattern,type PatternState,type InstanceRef,type Default}
    from "@commonfabric/pattern-language";
type Page = InstanceRef<{}>;
type State = {saved?:Page; matches:Default<number,0>};
const remember = handler<{page:Page},State>(({page},s)=>{
    if (s.saved===page) s.matches+=1;
    s.saved=page;
});
export const Book = pattern((s:PatternState<State>)=>({
    remember:remember(s),matches:s.matches
}));
"#;
    let remember = |person| far_call(call(person, "remember", json!({"page":"page"})));
    let steps = [
        scalar(Reader, "matches", json!(0)),
        remember(Writer),
        remember(Agent),
        scalar(Reader, "matches", json!(1)),
    ];
    places(source, &[("matches", "number")], &steps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_reads_alike_in_every_place() {
    let more = json!({ "notes": [{ "text": "two", "bold": true }, { "text": "three" }] });
    let steps = [
        scalar(Owner, "secret", json!("for the owner")),
        read(Writer, "secret", json!(null))
            .missing(UnavailableReason::Refused)
            .until(Refused(ReasonClass::NotFound), "1.5"),
        far_call(call(
            Writer,
            "write",
            json!({ "notes": [{ "text": "one" }] }),
        )),
        far_call(call(Agent, "write", more)),
        read(Reader, "notes", json!(["one", "**two**", "three"]))
            .except(TwoNodes, Refused(ReasonClass::NotFound), "9.8")
            .except(TwoServers, Refused(ReasonClass::NotFound), "9.6 and 9.8"),
        look(Reader, "**two**")
            .except(TwoSpaces, Shown(NOT_DRAWN.into()), "12.3")
            .except(TwoNodes, Shown(NOT_DRAWN.into()), "12.6")
            .except(TwoServers, Shown(NOT_DRAWN.into()), "12.6"),
    ];
    let outputs = [("secret", "string"), ("notes", "string[]")];
    places(BOARD, &outputs, &steps).await;
}

/// The page already refers to the board when the owner closes its total.
/// The agent has the writer's access, before and after the save (LABEL-72).
#[tokio::test(flavor = "multi_thread")]
async fn a_stricter_label_closes_a_stored_value_in_every_place() {
    let private = BOARD
        .replace(
            "total: Default<number, 0>",
            "total: Confidential<Default<number, 0>, Own>",
        )
        .replace("total: number;", "total: Confidential<number, Own>;");
    let hidden = |person| {
        read(person, "total", json!(null))
            .missing(UnavailableReason::Refused)
            .until(Refused(ReasonClass::NotFound), "1.5")
    };
    let steps = [
        far_call(call(Owner, "add", json!({"by": 7}))),
        scalar(Reader, "total", json!(7)),
        scalar(Agent, "total", json!(7)),
        save(private),
        scalar(Owner, "total", json!(7)),
        hidden(Reader),
        hidden(Writer),
        hidden(Agent),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}

/// The rule reads the pattern and stores each new total. It runs as the person
/// who created its instance.
///
/// In another space, the rule runs, and its write is refused: what it read is
/// limited to the readers of the other space, and a field without declared
/// readers counts as public. That exception stays until change 2.5, which needs
/// 2.3a and lets the rule store the total, because both spaces have the same
/// readers. A rule does not read another server at all before change 9.8.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_runs_alike_in_every_place() {
    let by = |by: u32| json!({ "by": by });
    let gaps = |step: Step| {
        step.except(TwoSpaces, Refused(ReasonClass::Policy), "2.5")
            .except(TwoNodes, Shown(json!(null)), "9.8 and 9.9")
            .except(TwoServers, Shown(json!(null)), "9.8 and 9.9")
    };
    let steps = [
        gaps(wakes(Writer, "add", by(2), "total", json!(2))),
        gaps(wakes(Writer, "add", by(3), "total", json!(5)).while_open()),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}

/// The selected note can be outside the visible window. An agent acting for
/// the writer reads the same note as the other members of the space.
#[tokio::test(flavor = "multi_thread")]
async fn a_selection_outside_the_window_reads_alike_in_every_place() {
    let pattern = r#"
import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Note {at: number; title: string}
interface State {notes: Default<Note[], []>; selected?: Note}
const fill = handler<void, State>((_, s) => {
  s.notes.push({at: 1, title: "first"});
  s.notes.push({at: 2, title: "last"});
  s.selected = s.notes.find(n => n.at === 1);
});
export const Board = pattern((s: PatternState<State>) => ({
  fill: fill(s),
  title: s.selected?.title ?? "none",
  [UI]: <main><i>{s.selected?.title}</i>
    {s.notes.toSorted((a,b) => b.at-a.at).slice(0,1).map(n => <p>{n.title}</p>)}
  </main>,
}));
"#;
    let steps = [
        far_call(call(Writer, "fill", json!({}))),
        scalar(Reader, "title", json!("first")),
        scalar(Agent, "title", json!("first")),
    ];
    places(pattern, &[("title", "string")], &steps).await;
}
