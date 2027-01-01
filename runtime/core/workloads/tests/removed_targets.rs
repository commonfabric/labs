//! A stored reference stays after its row is removed (DATA-15, DATA-54).
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_test_plan};

const LINKS: &str = r#"import {type Default, handler, isUnavailable, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Task { title: string }
interface Link { note: string; task: Task; also?: Task; place: { task?: Task } }
type State = {
  tasks: Default<Task[], []>;
  links: Default<Link[], []>;
  picked?: Task;
  seen: Default<string, "">;
};
const add = handler<{ title: string }, State>(({ title }, s) => { s.tasks.push({ title }); });
const link = handler<{ task: Task; note: string }, State>(({ task, note }, s) => {
  s.links.push({ task, note, also: task, place: { task } });
});
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
const pick = handler<{ task: Task }, State>(({ task }, s) => { s.picked = task; });
const assign = handler<{ link: Link; task: Task }, State>(({ link, task }, s) => {
  const found = s.links.find((l) => l === link);
  if (found !== undefined) { found.task = task; found.also = task; }
});
const unlink = handler<{ link: Link }, State>(({ link }, s) => { s.links.remove(link); });
const rename = handler<{ note: string }, State>(({ note }, s) => { for (const l of s.links) l.note = note; });
const optional = handler<void, State>((_, s) => {
  s.seen = s.links.map((l) => l.also?.title ?? "none").join(",") + ":" + (s.picked === undefined ? "none" : "one");
});
const tested = handler<void, State>((_, s) => {
  s.seen = s.links.map((l) => isUnavailable(l.task.title) ? "gone" : l.task.title).join(",");
});
const required = handler<void, State>((_, s) => { s.seen = s.links.map((l) => l.task.title).join(","); });
export const Links = pattern((s: PatternState<State>) => ({
  tasks: s.tasks, links: s.links, seen: s.seen, count: s.links.length,
  add: add(s), link: link(s), remove: remove(s), pick: pick(s), assign: assign(s),
  unlink: unlink(s), rename: rename(s), optional: optional(s), tested: tested(s), required: required(s),
  notes: s.links.map((l) => l.note),
  also: s.links.map((l) => l.also?.title ?? "none"),
  place: s.links.map((l) => l.place.task === undefined ? "none" : l.place.task.title),
  held: s.links.filter((l) => l.also !== undefined).length,
  known: s.links.map((l) => s.tasks.find((t) => t === l.task)?.title ?? "none"),
  sorted: s.links.toSorted((a, b) => (a.also?.title ?? "") < (b.also?.title ?? "") ? -1 : 1).map((l) => l.note),
  picked: s.picked?.title ?? "none",
  [UI]: <section>
    <ul role="group" aria-label="Rows">{s.links.map((l) =>
      <li>{l.note}:{isUnavailable(l.task.title) ? "gone" : l.task.title};</li>)}</ul>
    <p role="status" aria-label="Picked">{s.picked ? s.picked.title : "none"}</p>
  </section>
}));"#;

fn run(source: &str, steps: &str) -> Report {
    let test = format!(
        r#"import {{button, control, test}} from "@commonfabric/pattern-language/test";
import {{Links}} from "./main.tsx";
export const removed = test("removed", (t) => {{
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const lin = t.reader("Lin");
  const page = Links({{}});
  return [{steps}];
}});"#
    );
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test),
            ("main.tsx".into(), source.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    run_test_plan(&plan, 7, None)
}

fn passes(source: &str, steps: &str) {
    let report = run(source, steps);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Two links, and the row that the first one names is gone.
const REMOVED: &str = r#"
  ada.sends(page.add, { title: "A" }),
  ada.sends(page.add, { title: "B" }),
  ada.sends(page.link, ({ read }) => ({ task: read(page.tasks)[0], note: "one" })),
  ada.sends(page.link, ({ read }) => ({ task: read(page.tasks)[1], note: "two" })),
  ada.sends(page.pick, ({ read }) => ({ task: read(page.tasks)[0] })),
  ada.sees(page.also, ["A", "B"]),
  ada.sees(control("group", "Rows").textContent, "one:A;two:B;"),
  ada.sends(page.remove, ({ read }) => ({ task: read(page.tasks)[0] })),"#;

#[test]
fn a_view_keeps_every_other_row_and_value() {
    passes(
        LINKS,
        &format!(
            r#"{REMOVED}
  ada.sees(page.tasks, [{{ title: "B" }}]),
  ada.sees(page.count, 2),
  ada.sees(page.notes, ["one", "two"]),
  ada.sees(page.also, ["none", "B"]),
  ada.sees(page.place, ["none", "B"]),
  ada.sees(page.known, ["none", "B"]),
  ada.sees(page.held, 1),
  ada.sees(page.sorted, ["one", "two"]),
  ada.sees(page.picked, "none"),
  ada.sees(control("group", "Rows").textContent, "one:gone;two:B;"),
  ada.sees(control("status", "Picked").textContent, "none"),
  lin.sees(control("group", "Rows").textContent, "one:gone;two:B;"),
  lin.sees(page.also, ["none", "B"]),"#
        ),
    );
}

#[test]
fn a_handler_reads_an_optional_reference_as_absent_and_cannot_read_a_required_one() {
    passes(
        LINKS,
        &format!(
            r#"{REMOVED}
  ada.sends(page.optional, undefined),
  ada.sees(page.seen, "none,B:none"),
  ada.sends(page.tested, undefined),
  ada.sees(page.seen, "gone,B"),
  ada.sends(page.rename, {{ note: "new" }}),
  ada.sees(page.notes, ["new", "new"]),"#
        ),
    );
    let refused = run(
        LINKS,
        &format!(r#"{REMOVED} ada.sends(page.required, undefined),"#),
    );
    assert_eq!(refused.kind, ResultKind::TestFailed, "{refused}");
    let failure = refused.tests[0].failure.as_ref().unwrap();
    assert!(
        failure.detail.contains("not-found") || failure.detail.contains("NotFound"),
        "{refused}"
    );
}

#[test]
fn a_link_to_a_removed_row_gets_another_row_or_is_removed() {
    passes(
        LINKS,
        &format!(
            r#"{REMOVED}
  ada.sends(page.assign, ({{ read }}) => ({{ link: read(page.links)[0], task: read(page.tasks)[0] }})),
  ada.sees(control("group", "Rows").textContent, "one:B;two:B;"),
  ada.sees(page.also, ["B", "B"]),
  ada.sends(page.remove, ({{ read }}) => ({{ task: read(page.tasks)[0] }})),
  ada.sees(control("group", "Rows").textContent, "one:gone;two:gone;"),
  ada.sends(page.unlink, ({{ read }}) => ({{ link: read(page.links)[0] }})),
  ada.sees(control("group", "Rows").textContent, "two:gone;"),
  ada.sends(page.add, {{ title: "C" }}),
  ada.sees(control("group", "Rows").textContent, "two:gone;"),"#
        ),
    );
}

/// Each person sees their own tasks. `LINKS` is the type of the list of links.
const OWN: &str = r#"import {type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler, isUnavailable, listWithSkip, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Task { title: string }
interface Link { task: Task; also?: Task }
interface State { tasks: AllowListingSkip<Confidential<Default<Task[], []>, Own>>; links: LINKS }
const add = handler<{ title: Confidential<string, Own> }, State>(({ title }, s) => { s.tasks.push({ title }); });
const link = handler<{ task: Task }, State>(({ task }, s) => { s.links.push({ task, also: task }); });
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
const unlink = handler<{ link: Link }, State>(({ link }, s) => { s.links.remove(link); });
export const Links = pattern((s: PatternState<State>) => {
  const toLink = link(s);
  const toRemove = remove(s);
  const toUnlink = unlink(s);
  return { add: add(s), [UI]: <section>
    <ul role="group" aria-label="Tasks">{listWithSkip(s.tasks).map((t) => <li>{t.title};
      <button onClick={() => toLink({ task: t })}>Link {t.title}</button>
      <button onClick={() => toRemove({ task: t })}>Remove {t.title}</button></li>)}</ul>
    {ALL.map((l) => <p role="note" aria-label="Link">{isUnavailable(l.task.title) ? "gone" : l.task.title}:{l.also?.title ?? "none"}
      <button onClick={() => toUnlink({ link: l })}>Unlink</button></p>)}
  </section> };
});"#;

/// Nobody loses the rest of a list because they removed their own task.
#[test]
fn an_author_keeps_their_list_after_they_removed_their_own_row() {
    let own = OWN
        .replace(
            "links: LINKS",
            "links: AllowListingSkip<Confidential<Default<Link[], []>, Own>>",
        )
        .replace("ALL.map", "listWithSkip(s.links).map")
        // What a press sends limits nobody. The title makes the link private.
        .replace("s.links.push(", "if (task.title !== \"\") s.links.push(");
    let links = r#"control("note", "Link").all.textContent"#;
    passes(
        &own,
        &format!(
            r#"
  ada.sends(page.add, {{ title: "A" }}),
  ada.sends(page.add, {{ title: "B" }}),
  sam.sends(page.add, {{ title: "S" }}),
  ada.presses(button("Link A", page)),
  ada.presses(button("Link B", page)),
  sam.presses(button("Link S", page)),
  ada.sees({links}, ["A:AUnlink", "B:BUnlink"]),
  sam.sees({links}, ["S:SUnlink"]),
  ada.presses(button("Remove A", page)),
  ada.sees({links}, ["gone:noneUnlink", "B:BUnlink"]),
  sam.sees({links}, ["S:SUnlink"]),
  sam.presses(button("Remove S", page)),
  ada.sees({links}, ["gone:noneUnlink", "B:BUnlink"]),
  sam.sees({links}, ["gone:noneUnlink"]),
  sam.presses(button("Unlink", page)),
  sam.sees({links}, []),"#
        ),
    );
}

/// Others see the link and nothing of the row, also not that it is removed. The
/// optional field is not absent for the author either, because others can read
/// the reference (DATA-15).
#[test]
fn a_shared_link_to_a_private_row_shows_others_nothing_of_the_row() {
    let shared = OWN
        .replace("links: LINKS", "links: Default<Link[], []>")
        .replace("ALL.map", "s.links.map");
    passes(
        &shared,
        r#"
  ada.sends(page.add, { title: "A" }),
  ada.presses(button("Link A", page)),
  ada.sees(control("note", "Link").all.textContent, ["A:AUnlink"]),
  lin.sees(control("note", "Link").all.textContent, ["gone:Unlink"]),
  ada.presses(button("Remove A", page)),
  ada.sees(control("note", "Link").all.textContent, ["gone:Unlink"]),
  lin.sees(control("note", "Link").all.textContent, ["gone:Unlink"]),"#,
    );
}

/// References in a list, in the fields of a person and of a tab, and in a rule.
const ALBUMS: &str = r#"import {type Default, handler, isUnavailable, once, pattern, type PatternState, type PerSession, type PerUser, UI} from "@commonfabric/pattern-language";
interface Task { title: string }
interface Album { name: string; tasks: Task[] }
interface Link { task?: Task; note: string }
type State = {
  tasks: Default<Task[], []>;
  albums: Default<Album[], []>;
  links: Default<Link[], []>;
  log: Default<{ text: string }[], []>;
  loose?: PerUser<Task>;
  open?: PerSession<Task>;
};
const add = handler<{ title: string }, State>(({ title }, s) => { s.tasks.push({ title }); });
const album = handler<{ tasks: Task[] }, State>(({ tasks }, s) => { s.albums.push({ name: "all", tasks }); });
const link = handler<{ task: Task; note: string }, State>(({ task, note }, s) => { s.links.push({ task, note }); });
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
const keep = handler<{ task: Task }, State>(({ task }, s) => { s.loose = task; });
const open = handler<{ task: Task }, State>(({ task }, s) => { s.open = task; });
const noted = handler<{ text: string }, State>(({ text }, s) => { s.log.push({ text }); });
export const Links = pattern((s: PatternState<State>) => {
  const log = noted(s);
  return {
    tasks: s.tasks, log: s.log.map((l) => l.text), noted: log,
    add: add(s), album: album(s), link: link(s), remove: remove(s), keep: keep(s), open: open(s),
    loose: s.loose?.title ?? "none", opened: s.open?.title ?? "none",
    sent: s.links.map((l) => {
      const title = l.task?.title ?? "none";
      return { error: once(log, { text: l.note + ":" + title }, title).error };
    }),
    sizes: s.albums.map((a) => a.tasks.length),
    [UI]: <section>{s.albums.map((a) => <p role="note" aria-label="Album">{a.name}:{
      a.tasks.map((t) => (isUnavailable(t.title) ? "gone" : t.title) + ";").join("")}</p>)}</section>
  };
});"#;

#[test]
fn a_reference_in_a_list_in_an_own_field_and_in_a_rule() {
    passes(
        ALBUMS,
        r#"
  ada.sends(page.add, { title: "A" }),
  ada.sends(page.add, { title: "B" }),
  ada.sends(page.album, ({ read }) => ({ tasks: [read(page.tasks)[0], read(page.tasks)[1]] })),
  ada.sends(page.keep, ({ read }) => ({ task: read(page.tasks)[0] })),
  sam.sends(page.keep, ({ read }) => ({ task: read(page.tasks)[1] })),
  ada.sends(page.open, ({ read }) => ({ task: read(page.tasks)[0] })),
  ada.sees(page.opened, "A"),
  ada.sends(page.link, ({ read }) => ({ task: read(page.tasks)[0], note: "one" })),
  ada.sees(control("note", "Album").textContent, "all:A;B;"),
  ada.sees(page.log, ["one:A"]),
  ada.sends(page.remove, ({ read }) => ({ task: read(page.tasks)[0] })),
  ada.sees(control("note", "Album").textContent, "all:gone;B;"),
  lin.sees(control("note", "Album").textContent, "all:gone;B;"),
  ada.sees(page.sizes, [2]),
  ada.sees(page.loose, "none"),
  ada.sees(page.opened, "none"),
  sam.sees(page.loose, "B"),
  ada.sends(page.link, ({ read }) => ({ task: read(page.tasks)[0], note: "two" })),
  ada.sees(page.log, ["one:A", "one:none", "two:B"]),"#,
    );
}

/// A shared list of links to tasks that belong to one person each.
const OWN_TASKS: &str = r#"import {type Default, handler, isUnavailable, pattern, type PatternState, type PerUser} from "@commonfabric/pattern-language";
interface Task { title: string }
interface Link { note: string; task: Task; also?: Task }
type State = { tasks: PerUser<Default<Task[], []>>; links: Default<Link[], []> };
const add = handler<{ title: string }, State>(({ title }, s) => { s.tasks.push({ title }); });
const link = handler<{ task: Task; note: string }, State>(({ task, note }, s) => { s.links.push({ task, note, also: task }); });
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
export const Links = pattern((s: PatternState<State>) => ({
  tasks: s.tasks, add: add(s), link: link(s), remove: remove(s),
  notes: s.links.map((l) => l.note),
  shown: s.links.map((l) => isUnavailable(l.task.title) ? "not here" : l.task.title),
}));"#;

#[test]
fn a_shared_list_can_refer_to_a_row_that_only_one_person_has() {
    passes(
        OWN_TASKS,
        r#"
  ada.sends(page.add, { title: "A" }),
  sam.sends(page.add, { title: "S" }),
  ada.sends(page.link, ({ read }) => ({ task: read(page.tasks)[0], note: "one" })),
  sam.sends(page.link, ({ read }) => ({ task: read(page.tasks)[0], note: "two" })),
  ada.sees(page.notes, ["one", "two"]),
  sam.sees(page.notes, ["one", "two"]),
  ada.sees(page.shown, ["A", "not here"]),
  sam.sees(page.shown, ["not here", "S"]),
  ada.sends(page.remove, ({ read }) => ({ task: read(page.tasks)[0] })),
  ada.sees(page.shown, ["not here", "not here"]),
  sam.sees(page.shown, ["not here", "S"]),
  ada.sees(page.notes, ["one", "two"]),"#,
    );
}

#[test]
fn a_shared_edit_keeps_required_personal_and_session_values_without_defaults() {
    passes(
        r#"import {type Default, handler, pattern, type PatternState, type PerUser, type PerSession} from "@commonfabric/pattern-language";
interface Item { title: string; note: PerUser<string>; draft: PerSession<string> }
type State = { items: Default<Item[], []> };
const add = handler<void, State>((_, s) => {
  s.items.push({ title: "first", note: "mine", draft: "here" });
});
const rename = handler<void, State>((_, s) => {
  for (const item of s.items) item.title = "second";
});
export const Links = pattern((s: PatternState<State>) => ({
  add: add(s), rename: rename(s),
  titles: s.items.map(i => i.title),
  notes: s.items.map(i => i.note),
  drafts: s.items.map(i => i.draft),
}));"#,
        r#"
  ada.sends(page.add, undefined),
  sam.sends(page.rename, undefined),
  ada.sees(page.titles, ["second"]),
  ada.sees(page.notes, ["mine"]),
  ada.sees(page.drafts, ["here"]),"#,
    );
}

#[test]
fn a_personal_field_of_a_shared_row_loses_a_removed_choice() {
    passes(
        r#"import {type Default, handler, pattern, type PatternState, type PerUser, type PerSession} from "@commonfabric/pattern-language";
interface Choice { title: string }
type Vote = { title: string; pick?: PerUser<Choice>; draft?: PerSession<Choice> };
type State = { choices: PerUser<Default<Choice[], []>>; votes: Default<Vote[], []> };
const add = handler<void, State>((_, s) => {
  s.choices.push({ title: "soup" });
  s.votes.push({ title: "lunch" });
});
const pick = handler<{ choice: Choice }, State>(({ choice }, s) => {
  for (const vote of s.votes) { vote.pick = choice; vote.draft = choice; }
});
const clear = handler<void, State>((_, s) => {
  for (const vote of s.votes) { vote.pick = undefined; vote.draft = undefined; }
});
const remove = handler<{ choice: Choice }, State>(({ choice }, s) => { s.choices.remove(choice); });
export const Links = pattern((s: PatternState<State>) => ({
  choices: s.choices, add: add(s), pick: pick(s), clear: clear(s), remove: remove(s),
  empty: s.votes.map(v => v.pick === undefined),
  picks: s.votes.map(v => v.pick?.title ?? "none"),
  drafts: s.votes.map(v => v.draft?.title ?? "none"),
}));"#,
        r#"
  ada.sends(page.add, undefined),
  ada.sends(page.pick, ({ read }) => ({ choice: read(page.choices)[0] })),
  ada.sees(page.picks, ["soup"]),
  ada.sees(page.drafts, ["soup"]),
  sam.sees(page.picks, ["none"]),
  sam.sees(page.drafts, ["none"]),
  ada.sends(page.clear, undefined),
  ada.sees(page.empty, [true]),
  ada.sees(page.drafts, ["none"]),
  ada.sends(page.pick, ({ read }) => ({ choice: read(page.choices)[0] })),
  ada.sees(page.empty, [false]),
  ada.sends(page.remove, ({ read }) => ({ choice: read(page.choices)[0] })),
  ada.sees(page.empty, [true]),
  ada.sees(page.picks, ["none"]),
  ada.sees(page.drafts, ["none"]),"#,
    );
}

/// A tab and a person refer to rows that only this person has.
const OWN_CHOICE: &str = r#"import {type Confidential, type CurrentPrincipal, type Default, handler, pattern, type PatternState, type PerSession, type PerUser} from "@commonfabric/pattern-language";
interface Draft { title: string }
interface Secret { title: string }
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = {
  drafts: PerUser<Default<Draft[], []>>;
  secrets: Confidential<Default<Secret[], []>, Own>;
  draft?: PerSession<Draft>;
  secret?: PerSession<Confidential<Secret, Own>>;
  kept?: PerUser<Draft>;
};
const write = handler<{ title: string }, State>(({ title }, s) => { s.drafts.push({ title }); });
const hide = handler<{ title: string }, State>(({ title }, s) => { s.secrets.push({ title }); });
const choose = handler<{ draft: Draft }, State>(({ draft }, s) => { s.draft = draft; s.kept = draft; });
const pick = handler<{ secret: Secret }, State>(({ secret }, s) => { s.secret = secret; });
const clear = handler<{ draft: Draft }, State>(({ draft }, s) => { s.drafts.remove(draft); });
const forget = handler<{ secret: Secret }, State>(({ secret }, s) => { s.secrets.remove(secret); });
const next = handler<void, State>((_, s) => { s.drafts.push({ title: s.draft === undefined ? "new" : s.draft.title }); });
export const Links = pattern((s: PatternState<State>) => ({
  drafts: s.drafts, secrets: s.secrets,
  write: write(s), hide: hide(s), choose: choose(s), pick: pick(s),
  clear: clear(s), forget: forget(s), next: next(s),
  draft: s.draft?.title ?? "none", kept: s.kept?.title ?? "none", secret: s.secret?.title ?? "none",
}));"#;

#[test]
fn a_choice_of_a_row_that_only_one_person_has_becomes_empty() {
    passes(
        OWN_CHOICE,
        r#"
  ada.sends(page.write, { title: "D" }),
  ada.sends(page.hide, { title: "S" }),
  ada.sends(page.choose, ({ read }) => ({ draft: read(page.drafts)[0] })),
  ada.sends(page.pick, ({ read }) => ({ secret: read(page.secrets)[0] })),
  ada.sees(page.draft, "D"),
  ada.sees(page.kept, "D"),
  ada.sees(page.secret, "S"),
  ada.sends(page.clear, ({ read }) => ({ draft: read(page.drafts)[0] })),
  ada.sends(page.forget, ({ read }) => ({ secret: read(page.secrets)[0] })),
  ada.sees(page.draft, "none"),
  ada.sees(page.kept, "none"),
  ada.sees(page.secret, "none"),
  ada.sends(page.next, undefined),
  ada.sees(page.drafts, [{ title: "new" }]),"#,
    );
}

/// The identifier of the singleton holding the selection sorts before that of `ownLines`.
#[test]
fn a_tab_keeps_its_selection_until_it_removes_the_row() {
    passes(
        r#"import {type Default, handler, pattern, type PatternState, type PerSession} from "@commonfabric/pattern-language";
interface Line { text: string }
interface State {
  chosen?: PerSession<Line>;
  ownLines: PerSession<Default<Line[], []>>;
}
const add = handler<void, State>((_, s) => { s.ownLines.push({ text: "one" }); });
const choose = handler<void, State>((_, s) => { s.chosen = s.ownLines.at(0); });
const drop = handler<void, State>((_, s) => {
  const first = s.ownLines.at(0);
  if (first !== undefined) s.ownLines.remove(first);
});
export const Links = pattern((s: PatternState<State>) => ({
  add: add(s), choose: choose(s), drop: drop(s), chosen: s.chosen?.text ?? "none",
}));"#,
        r#"
  ada.sends(page.add, undefined),
  ada.sends(page.choose, undefined),
  ada.sees(page.chosen, "one"),
  ada.sends(page.drop, undefined),
  ada.sees(page.chosen, "none"),"#,
    );
}
