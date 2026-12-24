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
  type RequiresOwner, UI } from "@commonfabric/pattern-language";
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
const note = handler<{ text: string; bold: boolean }, State>(({ text, bold }, s) => {
  s.notes.push({ text: bold ? `**${text}**` : text });
});
const reset = handler<RequiresOwner<void>, State>((_, s) => {
  s.total = 100;
});
export const Board = pattern((s: PatternState<State>) => ({
  total: s.total,
  notes: s.notes.map((row) => row.text),
  secret: s.secret,
  add: add(s),
  note: note(s),
  reset: reset(s),
  [UI]: <ul>{s.notes.map((row) => <li>{row.text}</li>)}</ul>,
}));
"#;

/// What `TwoServers` answers to every call until a call reaches another server.
fn far_call(step: Step) -> Step {
    step.except(TwoServers, Refused(ReasonClass::NotFound), "9.7")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verb_answers_alike_in_every_place() {
    let by = |by: u32| json!({ "by": by });
    let steps = [
        read(Reader, "total", json!(0)),
        far_call(call(Writer, "add", by(2))),
        read(Reader, "total", json!(2)).while_away(UnavailableReason::Syncing),
        far_call(call(Agent, "add", by(3))),
        read(Agent, "total", json!(5)),
        far_call(call(Writer, "add", by(13)).refused(ReasonClass::Handler)),
        far_call(call(Reader, "add", by(1)).refused(ReasonClass::Policy)),
        far_call(call(Writer, "reset", json!({})).refused(ReasonClass::Policy)),
        read(Writer, "total", json!(5)),
        far_call(call(Owner, "reset", json!({}))),
        read(Writer, "total", json!(100)),
    ];
    places(BOARD, &[("total", "number")], &steps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_output_reads_alike_in_every_place() {
    let note = |text: &str, bold: bool| json!({ "text": text, "bold": bold });
    let steps = [
        read(Owner, "secret", json!("for the owner")),
        read(Writer, "secret", json!(null)).missing(UnavailableReason::Refused),
        far_call(call(Writer, "note", note("one", false))),
        far_call(call(Agent, "note", note("two", true))),
        read(Reader, "notes", json!(["one", "**two**"])),
        look(Reader, "**two**"),
    ];
    let outputs = [("secret", "string"), ("notes", "string[]")];
    places(BOARD, &outputs, &steps).await;
}
