//! Checks the facts about small patterns that differ in one respect.

use super::*;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};

/// Returns the page of a pattern with a list `s.items` and some handlers.
/// `body` is what it draws.
fn page_of(body: &str) -> Page {
    let source = r#"
import {type Default, type BlobRef, handler, type InstanceRef, members, pattern, type PatternState, type PerSession, UI} from "@commonfabric/pattern-language";
interface Item { title: string; done: Default<boolean, false>; counter?: InstanceRef<{ value: number }>; }
interface Note { text: string; photo: BlobRef }
interface State {
  items: Default<Item[], []>;
  notes: Default<Note[], []>;
  address: Default<string, "">;
  draft: PerSession<Default<string, "">>;
}
const toggle = handler<{ item: Item }, State>(({ item }, s) => {
  if (s.items.includes(item)) item.done = !item.done;
});
const copy = handler<{ item: Item }, State>(({ item }, s) => {
  s.address = `${item.counter?.value ?? 0}`;
});
const clear = handler<void, State>((_, s) => {
  for (const item of s.items.filter((item) => item.done)) s.items.remove(item);
});
const forget = handler<void, State>((_, s) => { for (const note of s.notes) s.notes.remove(note); });
const name = handler<{ title: string }, State>(({ title }, s) => {
  if (!s.items.some((item) => item.title === title)) s.address = title;
});
const stamp = handler<void, State>((_, s, context) => { s.address = `${context.time}`; });
const attach = handler<{ files: { file: BlobRef; name: string }[] }, State>((_, s) => { s.address = "file"; });
const draft = handler<{ value: string }, State>((e, s) => { s.draft = e.value; });
export const Entry = pattern((s: PatternState<State>) => {
  const press = toggle(s);
  const read = copy(s);
  const find = name(s);
  return { [UI]: <main>BODY</main> };
});"#
        .replace("BODY", body);
    page_from(source)
}

fn page_from(source: String) -> Page {
    page_with([("main.tsx", source.as_str())].into())
}

/// Returns the page of `main.tsx` in `modules`.
fn page_with(modules: BTreeMap<&str, &str>) -> Page {
    let modules = modules.into_iter();
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: modules
            .map(|(name, text)| (name.into(), text.into()))
            .collect(),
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
fn only_a_personal_selection_has_evidence_for_its_empty_default() {
    let source = r#"
import {pattern, UI, type Default, type PatternState, type PerSpace, type PerUser, type Principal, type CurrentPrincipal, type RequiresIntegrity} from "@commonfabric/pattern-language";
interface Person { principal: Principal; name: string }
type Selected = RequiresIntegrity<Person, readonly [{kind: "represents-principal"; subject: CurrentPrincipal}]>;
interface State { people: Default<Person[], []>; me?: SCOPE<Selected>; }
export const Entry = pattern((s: PatternState<State>) => ({
  [UI]: <p>{s.me === undefined ? "nobody" : s.me.name}</p>
}));"#;
    for (scope, checked) in [("PerSpace", true), ("PerUser", false)] {
        let page = page_from(source.replace("SCOPE", scope));
        assert_eq!(
            page.finished.contains(&Finished::Private),
            checked,
            "{scope}"
        );
    }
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
fn only_slices_with_literals_bound_a_list() {
    for (list, bound) in [
        ("s.items.slice(0, 3)", Some(3)),
        ("s.items.slice(10, 15)", Some(5)),
        ("s.items.slice(0, 9).slice(2, 4)", Some(2)),
        ("s.items.slice(-0.5)", None),
        ("s.items.slice(-0.5, 3)", Some(3)),
        ("s.items.slice(-5, 2)", Some(2)),
        ("s.items.slice(-4)", Some(4)),
        ("s.items.slice(-5, -2)", Some(3)),
        ("s.items.slice(0, -1)", None),
        ("s.items.slice(4)", None),
        ("[...s.items.slice(0, 3), ...s.items]", None),
        ("[...s.items.slice(0, 3), ...s.items.slice(0, 2)]", Some(5)),
    ] {
        let page = page_of(&format!(
            "{{({list}).map((item) => <p>{{item.title}}</p>)}}"
        ));
        assert_eq!(page.lists[0].bound, bound, "{list}");
    }
}

#[test]
fn a_picture_finishes_the_page_but_only_its_own_view_needs_that() {
    let page = page_of(
        "{s.notes.map((note) => <img src={note.photo} alt={note.text} />)}{s.items.map((item) => <p>{item.title}</p>)}",
    );
    assert_eq!(page.finished, [Finished::Destination].into());
    let list = &page.views[&page.lists[0].view];
    assert!(list.reads_rows && list.follows_from_rows());
    let others = page.views.values().filter(|view| !view.follows_from_rows());
    assert_eq!(
        others.map(|view| view.needs.clone()).collect::<Vec<_>>(),
        [BTreeSet::from([Need::File])]
    );
}

/// A guest asks for a file by its place in the view, and the server finds the
/// place in the finished view that it sent.
#[test]
fn a_guest_that_gets_a_file_finishes_its_view() {
    let source = r#"
import {guest, pattern, type BlobRef, type PatternState, type Default, UI} from "@commonfabric/pattern-language";
import type {Contract} from "./contract.ts";
interface State { title: Default<string, "">; photo?: BlobRef }
const Board = guest<Contract>({document: "./index.html", script: "./guest.js"});
export const Entry = pattern((s: PatternState<State>) => ({
  [UI]: <main><Board title="Board" card={CARD} /></main>,
}));"#;
    let contract = r#"import type {BlobRef} from "@commonfabric/pattern-language";
export interface Contract { inputs: {card: CARD}; verbs: {} }"#;
    for (card, shape, needs) in [
        ("{ title: s.title }", "{title: string}", BTreeSet::new()),
        (
            "{ title: s.title, photo: s.photo }",
            "{title: string; photo?: BlobRef}",
            [Need::File].into(),
        ),
    ] {
        let page = page_with(
            [
                ("main.tsx", source.replace("CARD", card).as_str()),
                ("contract.ts", &contract.replace("CARD", shape)),
                ("index.html", "<main></main>"),
                ("guest.js", "// guest"),
            ]
            .into(),
        );
        let local = needs.is_empty();
        assert!(
            page.views.values().all(|view| view.local == local),
            "{card}"
        );
        assert!(
            page.views.values().all(|view| view.needs == needs),
            "{card}"
        );
    }
}

/// The server finishes the list with the pictures. The list beside it goes to the
/// browser as rows.
#[test]
fn a_view_that_needs_the_server_keeps_no_other_view_there() {
    let page = page_of(
        "{s.notes.map((note) => <img src={note.photo} alt={note.text} />)}\
         {s.notes.map((note) => <p>{note.text}</p>)}\
         <button onClick={forget(s)}>Forget</button>",
    );
    let (local, finished): (Vec<_>, Vec<_>) = page.views.values().partition(|view| view.local);
    assert!(local.iter().any(|view| view.reads_rows));
    assert!(local.iter().all(|view| view.follows_from_rows()));
    assert!(!finished.is_empty());
    assert_ne!(page.controls[0].local, Shown::None);
}

#[test]
fn a_picture_holds_back_what_a_control_changes_in_the_same_view() {
    for (beside, shown, held_by) in [
        (
            "<img src={note.photo} alt={note.text} />",
            Shown::None,
            [Need::File].into(),
        ),
        ("<a href={note.text}>Open</a>", Shown::All, BTreeSet::new()),
    ] {
        let page = page_of(&format!(
            "{{s.notes.map((note) => <p>{{note.text}}{beside}</p>)}}\
             <button onClick={{forget(s)}}>Forget</button>"
        ));
        assert_eq!(page.controls[0].shown, shown, "{beside}");
        assert_eq!(page.controls[0].held_by, held_by, "{beside}");
    }
}

#[test]
fn a_control_has_a_preview_if_it_says_where_and_what() {
    let previews = |output: &str, attributes: &str| {
        let list = r#"{s.items.map((item) => <div>
          <span OUTPUT>{item.done ? "Done" : "Open"}</span>
          <button ATTRIBUTES onClick={() => press({ item })}>Finish</button>
          <input value={s.draft} onChange={draft(s)} />
        </div>)}"#;
        let page = page_of(
            &list
                .replace("OUTPUT", output)
                .replace("ATTRIBUTES", attributes),
        );
        let controls = page.controls.iter();
        let previews = controls.filter(|control| control.preview);
        previews.map(|control| control.tab).collect::<Vec<_>>()
    };
    let output = "data-pending-output={item.title}";
    let group = "data-pending-group={item.title}";
    let both = r#"data-pending-group={item.title} data-pending-text="Done""#;
    assert_eq!(previews(output, both), [false]);
    assert!(previews(output, group).is_empty());
    assert!(previews("", both).is_empty());
}

#[test]
fn a_stored_text_in_a_text_field_follows_from_the_row() {
    let page = page_of("{s.items.map((item) => <input value={item.title} />)}");
    let needs: BTreeSet<_> = page.views.values().flat_map(|view| &view.needs).collect();
    assert_eq!(needs, [&Need::TextField].into());
    assert!(page.views.values().all(View::follows_from_rows));
}

#[test]
fn a_value_of_another_instance_does_not_follow_from_the_row_that_names_it() {
    let page = page_of("{s.items.map((item) => <p>{item.counter?.value ?? 0}</p>)}");
    assert_eq!(page.finished, [Finished::Instances].into());
    let list = &page.views[&page.lists[0].view];
    assert_eq!(list.needs, [Need::Instances].into());
    assert!(!list.follows_from_rows());
}

#[test]
fn the_members_of_the_own_space_need_no_other_instance() {
    let page = page_of("<p>{members().length}</p>");
    assert!(page.views.values().all(View::follows_from_rows));
}

#[test]
fn a_control_belongs_to_the_step_that_its_handler_needs() {
    for (control, step, shown, tab) in [
        (
            r#"<input value={s.draft} onChange={draft(s)} />"#,
            Step::Predicted,
            Shown::All,
            true,
        ),
        (
            "<button onClick={clear(s)}>Clear</button>",
            Step::Predicted,
            Shown::All,
            false,
        ),
        (
            "<button onClick={stamp(s)}>Stamp</button>",
            Step::Predicted,
            Shown::Unread,
            false,
        ),
        (
            "<cf-file oncf-files={attach(s)} />",
            Step::Server,
            Shown::Unread,
            false,
        ),
        (
            r#"<button onClick={() => find({ title: "Milk" })}>Name</button>"#,
            Step::Predicted,
            Shown::Unread,
            false,
        ),
        (
            "{s.items.map(item => <button onClick={() => press({ item })}>Tick</button>)}",
            Step::Predicted,
            Shown::All,
            false,
        ),
    ] {
        let body = r#"<p>{s.draft}</p>{s.items.map(item => <p>{`${item.done}`}</p>)}"#;
        let page = page_of(&format!("{body}{control}"));
        let [found] = page.controls.as_slice() else {
            panic!("{control}")
        };
        assert_eq!(
            (found.step, found.shown, found.tab),
            (step, shown, tab),
            "{control}"
        );
    }
}

#[test]
fn a_control_that_copies_an_export_needs_the_server() {
    let page =
        page_of("{s.items.map(item => <button onClick={() => read({ item })}>Copy</button>)}");
    assert_eq!(page.controls[0].step, Step::Server);
}
