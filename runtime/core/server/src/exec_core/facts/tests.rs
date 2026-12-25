//! Checks the facts about small patterns that differ in one respect.

use super::*;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};

/// Returns the page of a pattern with a list `s.items` and three handlers.
/// `body` is what it draws.
fn page_of(body: &str) -> Page {
    let source = r#"
import {type Default, handler, pattern, type PatternState, type PerSession, UI} from "@commonfabric/pattern-language";
interface Item { title: string; done: Default<boolean, false>; }
interface State {
  items: Default<Item[], []>;
  address: Default<string, "">;
  draft: PerSession<Default<string, "">>;
}
const toggle = handler<{ item: Item }, State>(({ item }, s) => {
  if (s.items.includes(item)) item.done = !item.done;
});
const clear = handler<void, State>((_, s) => {
  for (const item of s.items.filter((item) => item.done)) s.items.remove(item);
});
const draft = handler<{ value: string }, State>((e, s) => { s.draft = e.value; });
export const Entry = pattern((s: PatternState<State>) => {
  const press = toggle(s);
  return { [UI]: <main>BODY</main> };
});"#
        .replace("BODY", body);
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
    let hash = commonfabric_core_ir::plan::decode_hashed_executable(&compiled.plan_bytes)
        .unwrap()
        .1;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("root.plan");
    std::fs::write(&file, &compiled.plan_bytes).unwrap();
    let assets = PlanAssets::load(&[file]).unwrap();
    let lock = compiled.updated_lock;
    let view = ViewId(lock.views.active["entry#Entry.[UI]"]);
    page(&assets, hash, &lock, view).unwrap()
}

#[test]
fn a_page_with_rows_of_the_space_needs_no_finished_view() {
    let page = page_of("{s.items.map((item) => <p>{item.title}</p>)}");
    assert!(page.finished.is_empty());
    assert!(!page.joined);
    assert!(page.views.values().all(View::follows_from_rows));
    assert_eq!(page.lists.len(), 1);
    assert_eq!(page.lists[0].bound, None);
}

#[test]
fn a_slice_bounds_a_list() {
    let page = page_of("{s.items.slice(0, 3).map((item) => <p>{item.title}</p>)}");
    assert_eq!(page.lists[0].bound, Some(3));
}

#[test]
fn a_link_finishes_the_page_but_only_its_own_view_needs_that() {
    let page = page_of("<a href={s.address}>Open</a>{s.items.map((item) => <p>{item.title}</p>)}");
    assert_eq!(page.finished, [Finished::Destination].into());
    let list = &page.views[&page.lists[0].view];
    assert!(list.reads_rows && list.follows_from_rows());
    let linked = page.views.values().filter(|view| !view.follows_from_rows());
    assert_eq!(
        linked.map(|view| view.needs.clone()).collect::<Vec<_>>(),
        [BTreeSet::from([Need::Destination])]
    );
}

#[test]
fn a_link_holds_back_what_a_control_changes_in_the_same_view() {
    let page = page_of(
        r#"<a href={s.address}>{s.draft}</a><input value={s.draft} onChange={draft(s)} />"#,
    );
    let [control] = page.controls.as_slice() else {
        panic!("{:?}", page.controls)
    };
    assert_eq!(control.shown, Shown::None);
    assert_eq!(control.held_by, [Need::Destination].into());
}

#[test]
fn a_stored_text_in_a_text_field_follows_from_the_row() {
    let page = page_of("{s.items.map((item) => <input value={item.title} />)}");
    let needs: BTreeSet<_> = page.views.values().flat_map(|view| &view.needs).collect();
    assert_eq!(needs, [&Need::TextField].into());
    assert!(page.views.values().all(View::follows_from_rows));
}

#[test]
fn a_control_belongs_to_the_step_that_its_handler_needs() {
    let page = page_of(
        r#"<input value={s.draft} onChange={draft(s)} />
        <button onClick={clear(s)}>Clear</button>
        {s.items.map((item) => <button onClick={() => press({ item })}>{`${item.done}`}</button>)}"#,
    );
    let found: BTreeSet<_> = page
        .controls
        .iter()
        .map(|control| (control.step, control.shown, control.tab))
        .collect();
    assert_eq!(
        found,
        [
            (Step::Predicted, Shown::All, true),
            (Step::Rows, Shown::All, false),
            (Step::WholeList, Shown::All, false),
        ]
        .into()
    );
}
