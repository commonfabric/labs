//! Checks the needs of the handlers and the views of small patterns.

use super::*;
use crate::{CompileRequest, CompileResponse, LockMode, compile_in_process};

/// Compiles a pattern with the handler body `press` and the text `shown`.
/// Returns the needs of the handler and those of all queries.
fn needs_of(press: &str, shown: &str) -> [Needs; 2] {
    let source = r#"
import {type Default, handler, type InstanceRef, members, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Item { title: string; done: Default<boolean, false>; other?: InstanceRef<{ value: number }>; }
interface State { items: Default<Item[], []>; address: Default<string, "">; }
const press = handler<{ item: Item; text: string }, State>(({ item, text }, s) => { PRESS });
export const Entry = pattern((s: PatternState<State>) => {
  const run = press(s);
  return { [UI]: (
    <main>
      <p>{members().length}</p>
      {s.items.map((item) => <button onClick={() => run({ item, text: "new" })}>{SHOWN}</button>)}
    </main>
  ) };
});"#
        .replace("PRESS", press)
        .replace("SHOWN", shown);
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) =
        commonfabric_core_ir::plan::decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let handlers = plan.handlers.values().map(|handler| handler.function);
    let queries = plan.queries.values();
    let queries = queries.flat_map(|query| query.dependencies(&plan).functions);
    [needs(&plan, handlers), needs(&plan, queries)]
}

#[test]
fn a_handler_needs_what_its_list_calls_need() {
    let of = |press| needs_of(press, "item.title")[0];
    assert!(of("s.items.remove(item);").row);
    assert!(of("s.address = item.title;").row);
    assert!(of("item.done = true;").row);
    assert!(of("s.items.push({ title: s.address });").row);
    let lookup = of("if (s.items.some((i) => i.title === item.title)) s.address = \"\";");
    assert!(lookup.lookup && !lookup.whole_list, "{lookup:?}");
    let whole = of("for (const i of s.items) i.done = true;");
    assert!(whole.whole_list && !whole.lookup, "{whole:?}");
    let field = of("s.address = \"here\";");
    assert_eq!(field, Needs::default());
    assert_eq!(of("s.address = text;"), Needs::default());
}

#[test]
fn a_value_of_another_instance_is_a_member() {
    let of = |shown| needs_of("s.address = \"here\";", shown)[1];
    let own = of("item.title");
    assert!(!own.members && !own.elsewhere, "{own:?}");
    let field = of("item.other?.value ?? 0");
    assert!(field.members && !field.elsewhere, "{field:?}");
}
