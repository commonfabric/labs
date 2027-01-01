#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_test_plan};

#[test]
fn control_steps_use_the_web_presentation() {
    let page = r#"import {pattern, handler, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {count:number};
const add = handler<void,State>((_,s)=>{s.count++;});
export const Page = pattern((s:PatternState<State>)=>({
    count:s.count,
    [UI]: <div>Default</div>,
    [UI.web]: <button onClick={add(s)}>Add</button>
}));"#;
    let test = r#"import {button,test} from "@commonfabric/pattern-language/test";
import {Page} from "./page.tsx";
export const web = test("presses the web button",t=>{
    const ada=t.owner("Ada");
    const page=Page({count:0});
    return [ada.presses(button("Add",page)),ada.sees(page.count,1)];
});"#;
    for source in [
        page.to_owned(),
        page.replace("[UI]: <div>Default</div>,", ""),
    ] {
        let plan = compile_test_bundle(&CompileRequest {
            entry: "main.test.ts".into(),
            modules: [
                ("main.test.ts".into(), test.into()),
                ("page.tsx".into(), source),
            ]
            .into(),
            lock: None,
            lock_mode: LockMode::Init,
            edits: Default::default(),
            limits: Default::default(),
        })
        .unwrap();
        let report = run_test_plan(&plan, 0, None);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

#[test]
fn a_refused_style_fails_a_test_that_never_looks_at_the_view() {
    let source = r#"import {pattern, handler, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {css:Default<string,"color: red">; rows:Default<{css:string}[],[]>};
const paint = handler<string,State>((css,s)=>{s.css=css;});
const add = handler<string,State>((css,s)=>{s.rows.push({css});});
export const Page = pattern((s:PatternState<State>)=>({
    paint:paint(s),
    add:add(s),
    count:s.rows.length,
    [UI]: <ul style={s.css}>{s.rows.map(row=><li style={`width: 1px; ${row.css}`}>a</li>)}</ul>
}));"#;
    let report = |step: &str, rows: u32| {
        list_test(
            source,
            &format!(
                r#"import {{test}} from "@commonfabric/pattern-language/test";
import {{Page}} from "./main.tsx";
export const styles = test("reads only an output",t=>{{
    const ada=t.owner("Ada");
    const page=Page({{}});
    return [{step} ada.sees(page.count,{rows})];
}});"#
            ),
        )
    };
    assert_eq!(report("", 0).kind, ResultKind::Passed);
    let accepted = report(r#"ada.sends(page.paint,"color: blue"),"#, 0);
    assert_eq!(accepted.kind, ResultKind::Passed, "{accepted}");
    let failure = |report: &commonfabric_core_workloads::pattern_test::Report| {
        assert_eq!(report.kind, ResultKind::TestFailed);
        let failure = report.tests[0].failure.as_ref().unwrap();
        assert_eq!(failure.step, "the end of the test");
        assert!(failure.detail.contains("`float: left`"), "{report}");
    };
    failure(&report(
        r#"ada.sends(page.paint,"color: red; float: left"),"#,
        0,
    ));
    failure(&report(r#"ada.sends(page.add,"float: left"),"#, 1));
}

#[test]
fn a_refused_style_in_a_branch_that_is_not_shown_is_not_reported() {
    let source = r#"import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {on:boolean; shown:string; other:string};
export const Page = pattern((s:PatternState<State>)=>({
    on:s.on,
    [UI]: <div>
        {s.on ? <p style={s.shown}>a</p> : <p style={s.other}>b</p>}
        {s.on ? <b>c</b> : <b style={s.other}>d</b>}
    </div>
}));"#;
    let report = |shown: &str| {
        list_test(
            source,
            &format!(
                r#"import {{test}} from "@commonfabric/pattern-language/test";
import {{Page}} from "./main.tsx";
export const styles = test("reads only an output",t=>{{
    const ada=t.owner("Ada");
    const page=Page({{on:true,shown:"{shown}",other:"float: left"}});
    return [ada.sees(page.on,true)];
}});"#
            ),
        )
    };
    let accepted = report("color: red");
    assert_eq!(accepted.kind, ResultKind::Passed, "{accepted}");
    let refused = report("float: right");
    let failure = refused.tests[0].failure.as_ref().unwrap();
    assert!(failure.detail.contains("`float: right`"), "{refused}");
}

#[test]
fn a_refused_style_is_named_beside_a_condition_that_failed() {
    let source = r#"import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {on:boolean; shown:string; text:string};
const first = (text:string):string => { if (text==="") throw new Error("empty"); return text.slice(0,1); };
export const Page = pattern((s:PatternState<State>)=>({
    on:s.on,
    [UI]: <div>
        {first(s.text)==="a" ? <i>a</i> : <i>b</i>}
        {s.on ? <p style={s.shown}>c</p> : <p>d</p>}
        {first(s.text)==="a" ? <b>e</b> : <b>f</b>}
    </div>
}));"#;
    let report = |shown: &str| {
        list_test(
            source,
            &format!(
                r#"import {{test}} from "@commonfabric/pattern-language/test";
import {{Page}} from "./main.tsx";
export const styles = test("reads only an output",t=>{{
    const ada=t.owner("Ada");
    const page=Page({{on:true,shown:"{shown}",text:""}});
    return [ada.sees(page.on,true)];
}});"#
            ),
        )
    };
    let accepted = report("color: red");
    assert_eq!(accepted.kind, ResultKind::Passed, "{accepted}");
    let refused = report("float: right");
    let failure = refused.tests[0].failure.as_ref().unwrap();
    assert!(failure.detail.contains("`float: right`"), "{refused}");
}

#[test]
fn styles_are_checked_for_each_session_and_other_refusals_are_not() {
    let source = r#"import {pattern, UI, type Confidential, type Default, type PatternState,
  type Principal, type UserRole} from "@commonfabric/pattern-language";
type State = {
  css: string;
  staff: Principal[];
  names: Confidential<Default<string[], []>, readonly [UserRole<"staff">]>;
};
export const Page = pattern((s: PatternState<State>) => ({
  shown: "yes",
  [UI]: <ul style={s.css}>{s.names.map(name => <li>{name}</li>)}</ul>,
}));"#;
    let report = |css: &str, step: &str| {
        list_test(
            source,
            &format!(
                r#"import {{control, test}} from "@commonfabric/pattern-language/test";
import {{Page}} from "./main.tsx";
export const styles = test("shows names to staff",t=>{{
  const ada = t.owner("Ada");
  const lin = t.reader("Lin");
  const sam = t.writer("Sam");
  const page = Page({{css: "{css}", staff: [sam], names: ["Fig"]}});
  return [{step}];
}});"#
            ),
        )
    };
    // Only Sam can read the view.
    let looks = report(
        "color: red",
        r#"lin.sees(control("li", "").textContent, "")"#,
    );
    let failure = looks.tests[0].failure.as_ref().unwrap();
    assert_eq!(failure.detail, "projection refused: Refused", "{looks}");

    let reads = r#"lin.sees(page.shown, "yes")"#;
    let accepted = report("color: red", reads);
    assert_eq!(accepted.kind, ResultKind::Passed, "{accepted}");
    let refused = report("float: left", reads);
    let failure = refused.tests[0].failure.as_ref().unwrap();
    assert_eq!(failure.step, "the end of the test");
    assert!(failure.detail.contains("`float: left`"), "{refused}");
}

#[test]
fn provider_queries_read_the_current_argument_and_provider_rows() {
    let app = r#"import {handler, pattern, type InstanceRef, type Default, type PerSpace, type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{
    detail:(page:{number:number; start:number})=>{revision:number; threads:{title:string}[]};
    byRepo:(q:{repo:string})=>{title:string}[];
}>;
type State = { board:Board; selected:PerSpace<Default<number,1>> };
const next = handler<void, State>((_,s)=>{s.selected++;});
export const App = pattern((s:PatternState<State>)=>({
    next:next(s),
    revision:s.board.detail({number:s.selected,start:0}).revision,
    title:s.board.detail({number:s.selected,start:0}).threads.at(0)?.title ?? "missing",
    first:s.board.detail({number:1,start:0}).threads.at(0)?.title ?? "missing",
    other:s.board.byRepo({repo:"labs"}).at(0)?.title ?? "missing",
    empty:s.board.byRepo({repo:"elsewhere"}).length,
}));"#;
    let board = r#"import {pattern, handler, type PatternState, type Default, type PerSpace} from "@commonfabric/pattern-language";
type Item = {number:number; title:string; repo:string};
type State = {items:PerSpace<Default<Item[],[]>>};
const file=handler<Item,State>((item,s)=>{s.items.push(item);});
export const Board = pattern((s:PatternState<State>)=>({
    file:file(s),
    detail:(page:{number:number; start:number})=>({
        ignored:100, revision:s.items.length, threads:s.items.filter(item=>item.number===page.number).slice(page.start,page.start+1).map(item=>({number:item.number,title:item.title})),
    }),
    byRepo:(q:{repo:string})=>s.items.filter(item=>item.repo===q.repo).map(item=>({number:item.number,title:item.title})),
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const query = test("follows provider rows and caller arguments", t=>{
    const ada=t.owner("Ada");
    const board=Board({});
    const app=App({board});
    return [
        ada.sees(app.title,"missing"),
        ada.sends(board.file,{number:1,title:"First",repo:"cfs"}),
        ada.sees(app.revision,1),
        ada.sees(app.title,"First"),
        ada.sends(app.next,undefined),
        ada.sees(app.title,"missing"),
        ada.sends(board.file,{number:2,title:"Second",repo:"labs"}),
        ada.sees(app.title,"Second"),
        ada.sees(app.first,"First"),
        ada.sees(app.other,"Second"),
        ada.sees(app.empty,0),
    ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 4786, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_reference_to_an_instance_and_what_it_offers_can_be_null() {
    let app = r#"import {handler, pattern, type InstanceRef, type Default, type PatternState, type Verb} from "@commonfabric/pattern-language";
type Card = InstanceRef<{ note:string|null; tasks:{title:string; closed:string|null}[]; write:Verb<{note:string|null}>; closed:(q:{at:string|null})=>{title:string}[] }>;
type State = { chosen:Default<Card|null,null>; seen:Default<{card:Card|null; title:string}[],[]> };
const choose = handler<{card:Card|null; title:string}, State>(({card,title},s)=>{ s.chosen=card; s.seen.push({card,title}); });
const write = handler<{note:string|null}, State>(({note},s)=>{ const card=s.chosen; if (card!==null) card.write({note}); });
export const App = pattern((s:PatternState<State>)=>({
    choose:choose(s),
    write:write(s),
    note:s.chosen===null ? "no card" : s.chosen.note===null ? "null" : s.chosen.note,
    open:s.chosen===null ? 0 : s.chosen.tasks.filter(t=>t.closed===null).length,
    asked:s.chosen===null ? 0 : s.chosen.closed({at:null}).length,
    same:s.chosen===null ? 0 : s.chosen.closed({at:s.chosen.note}).length,
    seen:s.seen.map(e=>e.card===null ? `${e.title}: no card` : `${e.title}: ${e.card.note===null ? "null" : e.card.note}`),
}));"#;
    let card = r#"import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = { note:Default<string|null,null>; tasks:Default<{title:string; closed:string|null}[],[]> };
const write=handler<{note:string|null},State>(({note},s)=>{ s.note=note; s.tasks.push({title:"a",closed:note}); });
export const Card = pattern((s:PatternState<State>)=>({
    write:write(s), note:s.note, tasks:s.tasks.map(t=>({title:t.title,closed:t.closed})),
    closed:(q:{at:string|null})=>s.tasks.filter(t=>t.closed===q.at).map(t=>({title:t.title})),
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Card} from "./card.ts";
export const nulls = test("keeps null apart in a reference and in what it offers", t=>{
    const ada=t.owner("Ada");
    const card=Card({});
    const app=App({});
    return [
        ada.sees(app.note,"no card"),
        ada.sends(app.choose,{card:null,title:"first"}),
        ada.sends(app.choose,{card,title:"second"}),
        ada.sees(app.note,"null"),
        ada.sees(app.seen,["first: no card","second: null"]),
        ada.sends(card.write,{note:null}),
        ada.sends(card.write,{note:null}),
        ada.sees(app.open,2),
        ada.sees(app.asked,2),
        ada.sees(app.same,2),
        ada.sends(card.write,{note:"milk"}),
        ada.sees(app.note,"milk"),
        ada.sees(app.open,2),
        ada.sees(app.asked,2),
        ada.sees(app.same,1),
        ada.sees(app.seen,["first: no card","second: milk"]),
        ada.sends(app.choose,{card:null,title:"third"}),
        ada.sees(app.note,"no card"),
    ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("card.ts".into(), card.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 4786, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn instance_arrays_preserve_order_multiplicity_and_the_position_of_a_filter() {
    let app = r#"import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Row={repo:string;title:string};
export const App=pattern((s:PatternState<{board:InstanceRef<{items:Row[]}>}>)=>{
    const prefix=s.board.items.slice(0,2);
    const reversed=prefix.toReversed();
    return {reversed:reversed.at(0)?.title ?? "empty",
    titles:s.board.items.map(r=>r.title),
    first:s.board.items.slice(0,1).at(0)?.title ?? "empty",
    match:s.board.items.filter(r=>r.repo==="labs").slice(0,1).at(0)?.title ?? "empty",
    prefix:s.board.items.slice(0,1).filter(r=>r.repo==="labs").length,
};});"#;
    let board = r#"import {pattern,handler,type PatternState,type Default,type PerSpace} from "@commonfabric/pattern-language";
type Row={repo:string;title:string;extra:number};
type State={rows:PerSpace<Default<Row[],[]>>};
const replace=handler<{rows:Row[]},State>(({rows},s)=>{for(const r of s.rows.slice()) s.rows.remove(r);for(const r of rows)s.rows.push(r);});
export const Board=pattern((s:PatternState<State>)=>({
    replace:replace(s),
    items:s.rows.map(r=>({title:r.title,extra:r.extra,repo:r.repo})),
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const arrays=test("preserves the order of the provider",t=>{
    const ada=t.owner("Ada");
    const board=Board({});
    const app=App({board});
    return [
        ada.sees(app.first,"empty"),
        ada.sends(board.replace,{rows:[{title:"Other",repo:"cfs",extra:1},{title:"Found",repo:"labs",extra:2},{title:"Found",repo:"labs",extra:2}]}),
        ada.sees(app.titles,["Other","Found","Found"]),
        ada.sees(app.first,"Other"),
        ada.sees(app.reversed,"Found"),
        ada.sees(app.match,"Found"),
        ada.sees(app.prefix,0),
        ada.sends(board.replace,{rows:[{title:"Found",repo:"labs",extra:2},{title:"Other",repo:"cfs",extra:1}]}),
        ada.sees(app.titles,["Found","Other"]),
        ada.sees(app.prefix,1),
        ada.sends(board.replace,{rows:[]}),
        ada.sees(app.match,"empty"),
        ada.sees(app.titles,[]),
    ];
});"#;
    for board in [
        board.to_string(),
        board.replace("=>({\n    replace:replace(s),\n    items:s.rows.map(r=>({title:r.title,extra:r.extra,repo:r.repo})),\n})",
        "=>{const items=s.rows.map(r=>({title:r.title,extra:r.extra,repo:r.repo}));return {replace:replace(s),items};}"),
    ] {
        let plan = compile_test_bundle(&CompileRequest {
            entry: "main.test.ts".into(),
            modules: [
                ("main.test.ts".into(), test.into()),
                ("board.ts".into(), board),
                ("app.ts".into(), app.into()),
            ]
            .into(),
            lock: None,
            lock_mode: LockMode::Init,
            edits: Default::default(),
            limits: Default::default(),
        })
        .unwrap();
        let report = run_test_plan(&plan, 4786, None);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

fn app_report(app: &str, board: &str, test: &str) -> Report {
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    run_test_plan(&plan, 4786, None)
}

#[test]
fn a_handler_reads_the_current_members_of_an_instance() {
    let board = r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type Item = { title: string; size: number };
type State = { rows: Default<Item[], []> };
const add = handler<Item, State>((item, s) => { s.rows.push(item); });
export const Board = pattern((s: PatternState<State>) => ({
  add: add(s), count: s.rows.length, items: s.rows.map(row => ({ title: row.title, size: row.size })),
}));"#;
    let app = r#"import {handler, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Item = { title: string; size: number };
type State = {
  board: InstanceRef<{ count: number; items: Item[] }>;
  count: Default<number, 0>; titles: Default<string, "">; first: Default<string, "">;
};
const copy = handler<void, State>((_, s) => { s.count = s.board.count; });
const join = handler<void, State>((_, s) => {
  let titles = "";
  for (const item of s.board.items) titles += item.title;
  s.titles = titles;
});
const start = handler<void, State>((_, s) => {
  s.first = s.board.items.slice(0, 1).at(0)?.title ?? "none";
});
export const App = pattern((s: PatternState<State>) => ({
  copy: copy(s), join: join(s), start: start(s), count: s.count, titles: s.titles, first: s.first,
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("reads the members of a board", t => {
  const ada = t.owner("Ada");
  const board = Board({});
  const app = App({ board });
  return [
    ada.sends(app.start, undefined), ada.sees(app.first, "none"),
    ada.sends(board.add, { title: "a", size: 2 }),
    ada.sends(app.copy, undefined), ada.sees(app.count, 1),
    ada.sends(board.add, { title: "b", size: 5 }),
    ada.sees(app.count, 1),
    ada.sends(app.copy, undefined), ada.sees(app.count, 2),
    ada.sends(app.join, undefined), ada.sees(app.titles, "ab"),
    ada.sends(app.start, undefined), ada.sees(app.first, "a"),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// VIEW-84. Only staff can read the board's note. A handler that does not get to
/// a read of it runs for Ada. Sam reads it, so the refusal is about the write to
/// a field that everybody can read.
#[test]
fn a_handler_is_refused_when_its_actor_cannot_read_a_member() {
    let board = r#"import {pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = { staff: Principal[]; note: Confidential<Default<string, "open">, Staff>; count: Default<number, 3> };
export const Board = pattern((s: PatternState<State>) => ({ note: s.note, count: s.count }));"#;
    let app = r#"import {handler, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type State = { board: InstanceRef<{ note: string; count: number }>; count: Default<number, 0> };
const copy = handler<void, State>((_, s) => { s.count = s.board.count; });
const either = handler<void, State>((_, s) => {
  if (s.count > 5) s.count = s.board.note.length; else s.count += 4;
});
const check = handler<void, State>((_, s) => { if (s.board.note === "open") s.count = 0; });
export const App = pattern((s: PatternState<State>) => ({
  copy: copy(s), either: either(s), check: check(s), count: s.count,
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("reads the members of a board", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const board = Board({ staff: [sam] });
  const app = App({ board });
  return [
    ada.sends(app.copy, undefined), ada.sees(app.count, 3),
    ada.sends(app.either, undefined), ada.sees(app.count, 7),
    ada.sends(app.either, undefined).refused("not-found"),
    ada.sends(app.check, undefined).refused("not-found"), ada.sees(app.count, 7),
    sam.sends(app.check, undefined).refused("policy"), ada.sees(app.count, 7),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The server gives the same reasons. A handler does not read a record of which
/// a part failed.
#[test]
fn a_handler_is_refused_for_a_member_that_its_provider_cannot_compute() {
    let board = r#"import {pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { count: Default<number, 3> };
const small = (n: number): number => { if (n > 2) throw new Error("large"); return n; };
export const Board = pattern((s: PatternState<State>) => ({
  count: s.count, small: small(s.count), pair: { good: s.count, bad: small(s.count) },
}));"#;
    let app = r#"import {handler, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Board = { count: number; small: number; pair: { good: number; bad: number } };
type State = { board: InstanceRef<Board>; seen: Default<number, 0> };
const count = handler<void, State>((_, s) => { s.seen = s.board.count; });
const small = handler<void, State>((_, s) => { s.seen = s.board.small; });
const good = handler<void, State>((_, s) => { s.seen = s.board.pair.good; });
const bad = handler<void, State>((_, s) => { s.seen = s.board.pair.bad; });
export const App = pattern((s: PatternState<State>) => ({
  count: count(s), small: small(s), good: good(s), bad: bad(s), seen: s.seen,
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("reads members that failed", t => {
  const ada = t.owner("Ada");
  const board = Board({});
  const app = App({ board });
  return [
    ada.sends(app.count, undefined), ada.sees(app.seen, 3),
    ada.sends(app.small, undefined).refused("not-found"),
    ada.sends(app.good, undefined).refused("not-found"),
    ada.sends(app.bad, undefined).refused("not-found"),
    ada.sees(app.seen, 3),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_rule_reads_the_current_members_of_an_instance() {
    let board = r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { count: Default<number, 0> };
const add = handler<void, State>((_, s) => { s.count += 1; });
export const Board = pattern((s: PatternState<State>) => ({ add: add(s), count: s.count }));"#;
    let app = r#"import {handler, once, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type State = {
  board: InstanceRef<{ count: number }>;
  names: Default<{ name: string }[], []>; copies: Default<{ name: string; count: number }[], []>;
};
const add = handler<{ name: string }, State>(({ name }, s) => { s.names.push({ name }); });
const copy = handler<{ name: string }, State>(({ name }, s) => {
  s.copies.push({ name, count: s.board.count });
});
export const App = pattern((s: PatternState<State>) => {
  const copyName = copy(s);
  return { add: add(s), copyName, copies: s.copies, sent: s.names.map(row => once(copyName, { name: row.name })) };
});"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("reads the members of a board", t => {
  const ada = t.owner("Ada");
  const board = Board({});
  const app = App({ board });
  return [
    ada.sends(board.add, undefined), ada.sends(app.add, { name: "fig" }),
    ada.sends(board.add, undefined), ada.sends(app.add, { name: "plum" }),
    ada.sees(app.copies, [{ name: "fig", count: 1 }, { name: "plum", count: 2 }]),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// LABEL-93. Only a reviewed score carries what the app requires, for an event
/// that a person sends and for one that a rule sends. `add` does not read it.
#[test]
fn a_handler_runs_over_a_member_with_the_integrity_that_it_requires() {
    let board = r#"import {handler, pattern, type AddIntegrity, type Default, type PatternState, type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type State = { score: WriteAuthorizedBy<AddIntegrity<Default<number, 3>, "review">, typeof review> };
const review = handler<void, State>((_, s) => { s.score = 5; });
export const Board = pattern((s: PatternState<State>) => ({ review: review(s), score: s.score }));"#;
    let app = r#"import {handler, once, pattern, type Default, type InstanceRef, type PatternState, type RequiresIntegrity} from "@commonfabric/pattern-language";
type Board = InstanceRef<{ score: RequiresIntegrity<number, ["review"]> }>;
type State = {
  board: Board; score: Default<number, 0>;
  names: Default<{ name: string }[], []>; copies: Default<{ name: string; score: number }[], []>;
};
function current(board: Board): number { return board.score; }
const copy = handler<void, State>((_, s) => { s.score = s.board.score; });
const help = handler<void, State>((_, s) => { s.score = current(s.board); });
const add = handler<{ name: string }, State>(({ name }, s) => { s.names.push({ name }); });
const copyName = handler<{ name: string }, State>(({ name }, s) => {
  s.copies.push({ name, score: s.board.score });
});
export const App = pattern((s: PatternState<State>) => {
  const send = copyName(s);
  return {
    copy: copy(s), help: help(s), add: add(s), send, score: s.score, copies: s.copies,
    sent: s.names.map(row => once(send, { name: row.name })),
  };
});"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("requires a reviewed score", t => {
  const ada = t.owner("Ada");
  const board = Board({});
  const app = App({ board });
  return [
    ada.sends(app.copy, undefined).refused("not-found"),
    ada.sends(app.help, undefined).refused("not-found"),
    ada.sends(app.add, { name: "fig" }), ada.sees(app.copies, []), ada.sees(app.score, 0),
    ada.sends(board.review, undefined),
    ada.sends(app.copy, undefined), ada.sees(app.score, 5),
    ada.sends(app.help, undefined),
    ada.sends(app.add, { name: "plum" }), ada.sees(app.copies, [{ name: "plum", score: 5 }]),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A handler can ask whether a member is available, also through a function,
/// and read it only then. Only staff can read the note.
#[test]
fn a_handler_asks_whether_a_member_is_available_before_it_reads_it() {
    let board = r#"import {pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = { staff: Principal[]; note: Confidential<Default<string, "open">, Staff>; count: Default<number, 3> };
export const Board = pattern((s: PatternState<State>) => ({ note: s.note, count: s.count }));"#;
    let app = r#"import {handler, isUnavailable, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{ note: string; count: number }>;
type State = { board: Board; count: Default<number, 0> };
function hidden(board: Board): boolean { return isUnavailable(board.note); }
const ask = handler<void, State>((_, s) => { if (isUnavailable(s.board.note)) s.count = 1; });
const help = handler<void, State>((_, s) => { if (hidden(s.board)) s.count = 2; });
const other = handler<void, State>((_, s) => { if (!isUnavailable(s.board.count)) s.count = 3; });
const size = handler<void, State>((_, s) => { s.count = isUnavailable(s.board.note) ? 4 : s.board.note.length; });
export const App = pattern((s: PatternState<State>) => ({
  ask: ask(s), help: help(s), other: other(s), size: size(s), count: s.count,
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("asks about a member", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const board = Board({ staff: [sam] });
  const app = App({ board });
  return [
    ada.sends(app.ask, undefined), ada.sees(app.count, 1),
    ada.sends(app.help, undefined), ada.sees(app.count, 2),
    ada.sends(app.other, undefined), ada.sees(app.count, 3),
    ada.sends(app.size, undefined), ada.sees(app.count, 4),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A person who may not read a field of a board gets one answer for the field,
/// for what the board computes from it, and for a list. A handler may store the
/// answer for everyone. A view goes on without the values.
#[test]
fn a_computed_member_and_a_list_are_refused_as_a_field_is() {
    let board = r#"import {pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = { staff: Principal[]; note: Confidential<Default<string, "open">, Staff> };
export const Board = pattern((s: PatternState<State>) => ({ loud: s.note + "!", names: s.note.split("e") }));"#;
    let app = r#"import {handler, isUnavailable, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{ loud: string; names: string[] }>;
type State = { board: Board; count: Default<number, 0> };
const loud = handler<void, State>((_, s) => { if (isUnavailable(s.board.loud)) s.count = 1; });
const names = handler<void, State>((_, s) => { if (isUnavailable(s.board.names)) s.count = 2; });
export const App = pattern((s: PatternState<State>) => ({
  loud: loud(s), names: names(s), count: s.count,
  shown: isUnavailable(s.board.loud) ? "hidden" : s.board.loud,
  listed: isUnavailable(s.board.names) ? "hidden" : s.board.names.join(),
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const members = test("asks about a computed member", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const board = Board({ staff: [sam] });
  const app = App({ board });
  return [
    ada.sends(app.loud, undefined), ada.sees(app.count, 1),
    ada.sends(app.names, undefined), ada.sees(app.count, 2),
    ada.sees(app.shown, "hidden"), ada.sees(app.listed, "hidden"),
    sam.sees(app.shown, "open!"), sam.sees(app.listed, "op,n"),
  ];
});"#;
    let report = app_report(app, board, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn an_optional_singleton_array_keeps_one_wrapper() {
    let app = r#"import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{items?:{title:string}[]}>;
export const App=pattern((s:PatternState<{board:Board}>)=>{
    const items:{title:string}[]=s.board.items ?? [];
    return {title:items.at(0)?.title ?? "absent"};
});"#;
    let board = r#"import {pattern,type PatternState,handler,type PerSpace,type Default} from "@commonfabric/pattern-language";
type State={on:PerSpace<Default<boolean,false>>};
const flip=handler<void,State>((_,s)=>{s.on=!s.on;});
export const Board=pattern((s:PatternState<State>)=>({
    flip:flip(s),
    items:s.on?[{other:1,title:"present"}]:undefined,
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const optional=test("retains a present optional value",t=>{
    const ada=t.owner("Ada");
    const board=Board({});
    const app=App({board});
    return [ada.sees(app.title,"absent"),ada.sends(board.flip,undefined),ada.sees(app.title,"present"),ada.sends(board.flip,undefined),ada.sees(app.title,"absent")];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 4786, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_stored_instance_reference_reads_the_selected_board_after_a_change() {
    let app = r#"import {handler, pattern, myRole, type InstanceRef, type Default, type PerSpace, type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{revision:number}>;
type State = {
    board: PerSpace<Board>,
    other?: PerSpace<Board>,
    links: PerSpace<Default<{board:Board}[], []>>,
};
const select = handler<{value:Board}, State>(({value},s)=>{
    const previous=s.board;
    s.board=value;
    s.other=value;
    s.links.push({board:previous});
});
export const App = pattern((s:PatternState<State>)=>({
    select:select(s),
    revision:s.board.revision,
    role:myRole(s.board),
    other:s.other === undefined ? 0 : s.other.revision,
    linked:s.links.at(0)?.board.revision ?? 0,
}));"#;
    let board = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
export const Board = pattern((s:PatternState<{revision:number}>)=>({revision:s.revision}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const initial = test("supplies the stored board to a required member projection", t=>{
    const ada=t.owner("Ada");
    const first=Board({revision:1});
    const second=Board({revision:2});
    const app=App({board:first,other:second});
    return [
        ada.sees(app.revision,1),
        ada.sees(app.other,2),
        ada.sends(app.select,{value:second}),
        ada.sees(app.revision,2),
    ];
});
export const select = test("reads the selected board", t=>{
    const ada=t.owner("Ada");
    const first=Board({revision:1});
    const second=Board({revision:2});
    const app=App({board:first});
    return [
        ada.sees(app.revision,1),
        ada.sees(app.role,"owner"),
        ada.sees(app.other,0),
        ada.sees(app.linked,0),
        ada.sends(app.select,{value:second}),
        ada.sees(app.revision,2),
        ada.sees(app.other,2),
        ada.sees(app.linked,1),
    ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 4786, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Ben links Ada's board. His choice of a note keeps her authorship, and
/// changing the text computes a value that neither person wrote.
#[test]
fn a_text_that_another_instance_shows_keeps_its_author() {
    let board = r#"import {handler, pattern, type AuthoredByCurrentUser, type Default, type PatternState, type PerUser, type WriteAuthorizedBy} from "@commonfabric/pattern-language";
interface Note { text: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof add>> }
type State = { notes: Default<Note[], []>; open: PerUser<Default<boolean, true>> };
const add = handler<{ text: string }, State>(({ text }, s) => { s.notes.push({ text }); });
export const Board = pattern((s: PatternState<State>) => ({
  add: add(s),
  texts: s.notes.map(note => note.text),
  latest: s.notes.at(0)?.text ?? "",
  chosen: s.open ? s.notes.at(0)?.text ?? "" : "",
  changed: `${s.notes.at(0)?.text ?? ""}!`,
}));"#;
    let app = r#"import {handler, pattern, principalOf, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{ texts: string[]; latest: string; chosen: string; changed: string }>;
type State = { boards: Default<{ board: Board }[], []> };
const link = handler<{ board: Board }, State>(({ board }, s) => { s.boards.push({ board }); });
export const App = pattern((s: PatternState<State>, ctx) => ({
  link: link(s),
  own: s.boards.map(({ board }) => principalOf(board.chosen, "authored-by") === ctx.viewer),
  text: s.boards.map(({ board }) => board.chosen),
  listed: s.boards.map(({ board }) => principalOf(board.texts.at(0), "authored-by") !== undefined),
  latest: s.boards.map(({ board }) => principalOf(board.latest, "authored-by") !== undefined),
  chosen: s.boards.map(({ board }) => principalOf(board.chosen, "authored-by") !== undefined),
  changed: s.boards.map(({ board }) => principalOf(board.changed, "authored-by") !== undefined),
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const kept = test("keeps the author of a text of another instance", t => {
  const ada = t.owner("Ada"), ben = t.writer("Ben");
  const board = Board({});
  const app = App({});
  return [
    ada.sends(board.add, { text: "note" }),
    ben.sends(app.link, { board }),
    ben.sees(app.text, ["note"]),
    ben.sees(app.own, [false]),
    ada.sees(app.own, [true]),
    ada.sees(app.latest, [true]),
    ada.sees(app.changed, [false]),
    ada.sees(app.listed, [true]),
    ada.sees(app.chosen, [true]),
  ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 4786, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

// XSPACE-47. An instance that a handler creates answers the same reads as one
// bound at setup.
#[test]
fn a_created_instance_answers_queries_and_windows() {
    let main = r#"import {pattern,handler,UI,type Default,type InstanceRef,type PatternState,type PerSpace} from "@commonfabric/pattern-language";
type CardState={title:string;notes:string[]};
export const Card=pattern((s:PatternState<CardState>)=>({
    title:s.title,
    other:(q:{than:string})=>s.notes.filter(n=>n!==q.than).map(n=>({text:n})),
    all:s.notes.map(n=>({text:n})),
    [UI]:<p>{s.title}</p>,
}));
type Ref=InstanceRef<{title:string;other:(q:{than:string})=>{text:string}[];all:{text:string}[]}>;
type State={cards:PerSpace<Default<{card:Ref}[],[]>>};
const create=handler<{title:string},State>(({title},s)=>{
    const card:Ref=Card({title,notes:["one","two","three"]});
    s.cards.push({card});
});
export const Main=pattern((s:PatternState<State>)=>({
    create:create(s),
    titles:s.cards.map(r=>r.card.title),
    found:s.cards.map(r=>r.card.other({than:"two"}).map(n=>n.text).join(" ")),
    second:s.cards.map(r=>r.card.all.slice(1,2).at(0)?.text ?? "none"),
}));
"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {Main} from "./main.tsx";
export const created=test("reads a created card",t=>{
    const ada=t.owner("Ada");
    const main=Main({});
    return [
        ada.sends(main.create,{title:"Rye"}),
        ada.sees(main.titles,["Rye"]),
        ada.sees(main.found,["one three"]),
        ada.sees(main.second,["two"]),
    ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Runs a shop whose handler opens a bakery with the given arguments, and
/// states what the shop then shows.
fn bakery_test(edit: impl Fn(String) -> String, arguments: &str, steps: &str) -> String {
    let main = r#"import {pattern,handler,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type PerUser} from "@commonfabric/pattern-language";
interface Review {stars:Default<number,3>;by?:string;text:string;at?:{place:string};tags?:string[]}
type BakeryState={name:string;reviews:Default<Review[],[]>};
export const Bakery=pattern((s:PatternState<BakeryState>)=>({
    line:`${s.name} ${s.reviews.length}: ${s.reviews.map(r=>`${r.text} ${r.stars} ${r.by??"-"}`).join(", ")}`,
    [UI]:<p>{s.name}</p>,
}));
type Ref=InstanceRef<{line:string}>;
interface Visit {note:string;score:number}
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State={bakeries:Default<{bakery:Ref}[],[]>;visits:Default<Visit[],[]>;shared:Review[];secret:PerUser<Confidential<Default<string,"">,Own>>};
const open=handler<{text:string},State>(({text},s)=>{
    const bakery:Ref=Bakery({ARGUMENTS});
    s.bakeries.push({bakery});
});
const visit=handler<{note:string},State>(({note},s)=>{s.visits.push({note,score:4});});
const share=handler<{text:string},State>(({text},s)=>{s.shared.push({text});});
export const Main=pattern((s:PatternState<State>)=>({
    open:open(s),visit:visit(s),share:share(s),
    lines:s.bakeries.map(b=>b.bakery.line),
}));
"#
    .replace("ARGUMENTS", arguments);
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {Main} from "./main.tsx";
export const opened=test("opens a bakery",t=>{
    const ada=t.owner("Ada");
    const main=Main({shared:[]});
    return [STEPS];
});"#
        .replace("STEPS", steps);
    list_test(&edit(main), &tests).to_string()
}

// DATA-32. A list that a creating handler writes out holds the first rows of
// the new instance.
#[test]
fn a_handler_writes_out_the_first_rows_of_a_new_instance() {
    for (arguments, line) in [
        (r#"name:"Rye""#, "Rye 0: "),
        (r#"name:"Rye",reviews:[]"#, "Rye 0: "),
        (r#"name:"Rye",reviews:[{text}]"#, "Rye 1: Good 3 -"),
        (
            r#"name:"Rye",reviews:[{text,stars:5,by:"Bo"},{by:text===""?"Cy":undefined,text:"Fair"}]"#,
            "Rye 2: Good 5 Bo, Fair 3 -",
        ),
        (
            r#"name:"Rye",reviews:text===""?[]:[{text},{text:"Fair",stars:1}]"#,
            "Rye 2: Good 3 -, Fair 1 -",
        ),
        (
            r#"name:"Rye",reviews:text===""?undefined:[{text}]"#,
            "Rye 1: Good 3 -",
        ),
        (
            r#"name:"Rye",reviews:s.visits.map(v=>({text:v.note,stars:v.score}))"#,
            "Rye 2: Early 4 -, Late 4 -",
        ),
        (
            r#"name:"Rye",reviews:[{text},...s.visits.filter(v=>v.note!=="Early").map(v=>({text:v.note}))]"#,
            "Rye 2: Good 3 -, Late 3 -",
        ),
    ] {
        let report = bakery_test(
            |main| main,
            arguments,
            &format!(
                r#"ada.sends(main.visit,{{note:"Early"}}),ada.sends(main.visit,{{note:"Late"}}),
ada.sends(main.open,{{text:"Good"}}),ada.sees(main.lines,["{line}"]),
ada.sends(main.open,{{text:"Good"}}),ada.sees(main.lines,["{line}","{line}"])"#
            ),
        );
        assert!(report.contains("PASS"), "{arguments}: {report}");
    }
}

// LANG-35. A loop can create an instance with its first rows. An event creates
// at most one, so a pass that creates another refuses the event.
#[test]
fn a_handler_creates_an_instance_in_a_loop() {
    let create = r#"const bakery:Ref=Bakery({name:"Rye",reviews:[{text}]});
    s.bakeries.push({bakery});"#;
    let run = |looped: &str, steps: &str| {
        let edit = |main: String| {
            assert!(main.contains(create));
            let body = looped.replace("CREATE", create);
            main.replace(create, &format!("s.shared.push({{text}});{body}"))
                .replace("lines:s.", "shared:s.shared.length,lines:s.")
        };
        let steps = format!(
            r#"ada.sends(main.visit,{{note:"Early"}}),ada.sends(main.visit,{{note:"Late"}}),
ada.sends(main.open,{{text:"Late"}}){steps}"#
        );
        bakery_test(edit, r#"name:"Rye",reviews:[{text}]"#, &steps)
    };
    for looped in [
        r#"for(const note of ["Early","Late"]){if(note===text){CREATE break;}}"#,
        r#"for(const visit of s.visits){if(visit.note===text){CREATE break;}}"#,
        r#"for(const visit of s.visits){if(visit.note===text){CREATE return;}}"#,
        r#"let n=0;for(const visit of s.visits){n+=visit.score;if(visit.note!==text)continue;CREATE if(n>7)break;}"#,
        r#"for(let i=0;i<s.visits.length;i++){if(s.visits.at(i)?.note===text){CREATE break;}}"#,
        r#"let i=0;while(i<9){i++;if(i===4){CREATE break;}}"#,
        r#"do{CREATE}while(text==="");"#,
        r#"for(const visit of s.visits){for(let i=0;i<4;i++){if(visit.note===text&&i===2){CREATE break;}}}"#,
    ] {
        let report = run(
            looped,
            r#",ada.sees(main.lines,["Rye 1: Late 3 -"]),ada.sees(main.shared,1)"#,
        );
        assert!(report.contains("PASS"), "{looped}: {report}");
    }
    for looped in [
        r#"for(const note of ["Early","Late"]){CREATE}"#,
        r#"for(const visit of s.visits){CREATE}"#,
        r#"for(let i=0;i<2;i++){CREATE}"#,
        r#"let i=0;while(i<2){i++;CREATE}"#,
        r#"let i=0;do{i++;CREATE}while(i<2);"#,
        r#"for(const visit of s.visits){for(;;){CREATE break;}}"#,
    ] {
        let report = run(
            looped,
            r#".refused("unsupported"),ada.sees(main.lines,[]),ada.sees(main.shared,0)"#,
        );
        assert!(report.contains("PASS"), "{looped}: {report}");
    }
}

// A server makes the same instance. Nobody reads its text yet.
#[test]
fn a_creation_can_name_a_list_without_readers() {
    let main = r#"import {handler, pattern, UI, type Confidential, type Default, type InstanceRef, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Letter = { readers: Principal[]; text: Confidential<string, readonly [UserRole<"readers">]> };
type Card = { title: string };
export const Letters = pattern((s: PatternState<Letter>) => ({ title: "Letter", [UI]: <p>{s.text}</p> }));
type State = { cards: Default<{ card: InstanceRef<Card> }[], []> };
const write = handler<{ alone: boolean }, State>(({ alone }, s, { issuer }) => {
  const card: InstanceRef<Card> = Letters({ readers: alone ? [] : [issuer], text: "Hello" });
  s.cards.push({ card });
});
export const App = pattern((s: PatternState<State>) => ({ write: write(s), titles: s.cards.map(row => row.card.title) }));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const letters = test("letters", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.write, { alone: true }),
    ada.sees(app.titles, ["Letter"]),
    ada.sends(app.write, { alone: false }),
    ada.sees(app.titles, ["Letter", "Letter"]),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

// A function in a handler creates the instance of the call that runs.
#[test]
fn a_function_in_a_handler_creates_an_instance() {
    let create = r#"const bakery:Ref=Bakery({name:"Rye",reviews:[{text}]});
    s.bakeries.push({bakery});"#;
    let push = r#"const add=(name:string)=>{const bakery:Ref=Bakery({name,reviews:[{text}]});s.bakeries.push({bakery});};"#;
    let give = r#"const make=(name:string):Ref=>{const bakery:Ref=Bakery({name,reviews:[{text}]});return bakery;};"#;
    let run = |body: String, steps: &str| {
        let edit = |main: String| {
            assert!(main.contains(create));
            main.replace(create, &body)
        };
        let report = bakery_test(edit, r#"name:"Rye",reviews:[{text}]"#, steps);
        assert!(report.contains("PASS"), "{body}: {report}");
    };
    let one = r#"ada.sends(main.open,{text:"Good"}),ada.sees(main.lines,["Rye 1: Good 3 -"])"#;
    run(format!(r#"{push}add("Rye");"#), one);
    run(
        format!(r#"{give}s.bakeries.push({{bakery:make("Rye")}});"#),
        one,
    );
    run(
        format!(
            r#"{push}for(const name of ["Oat","Rye"]){{if(name==="Rye"){{add(name);break;}}}}"#
        ),
        one,
    );
    run(
        format!(r#"{push}if(text==="Good")add("Rye");else add("Oat");"#),
        r#"ada.sends(main.open,{text:"Good"}),ada.sends(main.open,{text:"Fair"}),
ada.sees(main.lines,["Rye 1: Good 3 -","Oat 1: Fair 3 -"])"#,
    );
    // The function can return before it creates.
    let found = r#"const make=(name:string):Ref|null=>{if(name==="")return null;for(const visit of s.visits){if(visit.note!==name)continue;const bakery:Ref=Bakery({name:"Rye",reviews:[{text}]});return bakery;}return null;};const bakery=make(text);if(bakery)s.bakeries.push({bakery});"#;
    run(
        found.into(),
        r#"ada.sends(main.visit,{note:"Good"}),ada.sends(main.open,{text:"Fair"}),
ada.sees(main.lines,[]),ada.sends(main.open,{text:"Good"}),ada.sees(main.lines,["Rye 1: Good 3 -"])"#,
    );
    // One event can create only one instance.
    run(
        format!(r#"{push}add("Rye");add("Oat");"#),
        r#"ada.sends(main.open,{text:"Good"}).refused("unsupported"),ada.sees(main.lines,[])"#,
    );
}

#[test]
fn a_handler_creates_an_instance_in_the_place_that_an_event_reaches() {
    let create = r#"const bakery:Ref=Bakery({name:"Rye",reviews:[{text}]});
    s.bakeries.push({bakery});"#;
    let run = |body: &str, steps: &str| {
        let edit = |main: String| {
            assert!(main.contains(create));
            main.replace(create, body)
        };
        let report = bakery_test(edit, r#"name:"Rye",reviews:[{text}]"#, steps);
        assert!(report.contains("PASS"), "{body}: {report}");
    };
    run(
        &format!(
            r#"if(text==="Good"){{{create}}}else{{const other:Ref=Bakery({{name:"Oat"}});s.bakeries.push({{bakery:other}});}}"#
        ),
        r#"ada.sends(main.open,{text:"Fair"}),ada.sends(main.open,{text:"Good"}),
ada.sees(main.lines,["Oat 0: ","Rye 1: Good 3 -"])"#,
    );
    // The event that reaches both creations changes nothing.
    run(
        &format!(
            r#"{create}if(text==="Good"){{const other:Ref=Bakery({{name:"Oat"}});s.bakeries.push({{bakery:other}});}}"#
        ),
        r#"ada.sends(main.open,{text:"Good"}).refused("unsupported"),ada.sees(main.lines,[]),
ada.sends(main.open,{text:"Fair"}),ada.sees(main.lines,["Rye 1: Fair 3 -"])"#,
    );
}

// A `null` stays apart from a value and from a missing one.
#[test]
fn the_first_rows_and_inputs_of_a_new_instance_can_hold_null() {
    for (arguments, line) in [
        (
            r#"name:null,reviews:[{text:null},{text},{text,by:null}]"#,
            "null 3: null none Bo?, Good none Bo?, Good none null",
        ),
        (
            r#"name:text===""?null:text,reviews:[{text:text===""?text:null,at:{place:null}}]"#,
            "Good 1: null null Bo?",
        ),
        (
            r#"name:null,reviews:s.visits.map(v=>({text:v.score===4?null:v.note}))"#,
            "null 1: null none Bo?",
        ),
    ] {
        let report = bakery_test(
            |main| {
                main.replace("{name:string;", "{name:string|null;")
                    .replace(r#"by?:string;text:string;at?:{place:string}"#, r#"by:Default<string|null,"Bo?">;text:string|null;at?:{place:string|null}"#)
                    .replace("${s.name}", "${s.name===null?\"null\":s.name}")
                    .replace(
                        r#"`${r.text} ${r.stars} ${r.by??"-"}`"#,
                        r#"`${r.text===null?"null":r.text} ${r.at===undefined?"none":r.at.place===null?"null":r.at.place} ${r.by===null?"null":r.by}`"#,
                    )
                    .replace("<p>{s.name}</p>", "<p/>")
                    .replace("s.shared.push({text})", "s.shared.push({text,by:null})")
            },
            arguments,
            &format!(
                r#"ada.sends(main.visit,{{note:"Early"}}),ada.sends(main.open,{{text:"Good"}}),ada.sees(main.lines,["{line}"])"#
            ),
        );
        assert!(report.contains("PASS"), "{arguments}: {report}");
    }
}

// Two lists of one row type stay apart, and a list needs no default to take
// its first rows.
#[test]
fn a_new_instance_keeps_its_lists_apart() {
    let report = bakery_test(
        |main| {
            main.replace(
                "reviews:Default<Review[],[]>};",
                "reviews:Default<Review[],[]>;old:Review[]};",
            )
            .replace(
                "    line:`",
                "    line:`${s.old.map(r=>r.text).join(\"+\")} then ",
            )
        },
        r#"name:"Rye",old:[{text:"Fair"},{text:"Poor"}],reviews:[{text}]"#,
        r#"ada.sends(main.open,{text:"Good"}),ada.sees(main.lines,["Fair+Poor then Rye 1: Good 3 -"])"#,
    );
    assert!(report.contains("PASS"), "{report}");
}

// LANG-59. Passing a collection of the creating pattern shares it.
#[test]
fn a_handler_shares_its_own_collection_with_a_new_instance() {
    let report = bakery_test(
        |main| main.replace("reviews:Default<Review[],[]>", "reviews:Review[]"),
        r#"name:"Rye",reviews:s.shared"#,
        r#"ada.sends(main.share,{text:"Before"}),ada.sends(main.open,{text:""}),
ada.sees(main.lines,["Rye 1: Before 3 -"]),
ada.sends(main.share,{text:"After"}),ada.sees(main.lines,["Rye 2: Before 3 -, After 3 -"])"#,
    );
    assert!(report.contains("PASS"), "{report}");
}

// Every row costs its event the work of a `push`, so a creation cannot write
// more rows than one event may.
#[test]
fn the_limits_of_one_event_count_the_first_rows() {
    for (words, accepted) in [(500, true), (20_000, false)] {
        let text = "a ".repeat(words);
        let outcome = if accepted {
            ""
        } else {
            r#".refused("budget")"#
        };
        let shown = if accepted { "[500]" } else { "[]" };
        let report = bakery_test(
            |main| {
                main.replace("line:string}>", "line:string;total:number}>")
                    .replace("    line:`", "    total:s.reviews.length,\n    line:`")
                    .replace("b=>b.bakery.line", "b=>b.bakery.total")
            },
            r#"name:"Rye",reviews:text.trim().split(" ").map(text=>({text}))"#,
            &format!(
                r#"ada.sends(main.open,{{text:"{text}"}}){outcome},ada.sees(main.lines,{shown})"#
            ),
        );
        assert!(
            report.contains("PASS"),
            "{words}: {}",
            &report[..report.len().min(2000)]
        );
    }
}

// The runner keeps a new instance as values and runs none of its events. A
// failure that follows from this names the reason.
#[test]
fn a_failure_names_the_events_that_a_new_instance_did_not_send() {
    let report = bakery_test(
        |main| {
            main.replace("import {pattern,", "import {once,pattern,")
                .replace("reviews:Default<Review[],[]>};", "reviews:Default<Review[],[]>;seen:Default<number,0>};\nconst look=handler<{by:number},{seen:number}>(({by},s)=>{s.seen+=by;});")
                .replace("(s:PatternState<BakeryState>)=>({", "(s:PatternState<BakeryState>)=>{const send=look(s);const sent=once(send,{by:1});return {send,")
                .replace("    line:`${s.name} ", "    line:`${s.seen}${sent.pending} ")
                .replace("[UI]:<p>{s.name}</p>,\n}));", "[UI]:<p>{s.name}</p>,\n};});")
        },
        r#"name:"Rye""#,
        r#"ada.sends(main.open,{text:""}),ada.sees(main.lines,["1false 0: "])"#,
    );
    let note = "`cf test` runs no event of an instance that a handler created";
    assert!(report.contains("FAIL") && report.contains(note), "{report}");
}

// A new instance has no label of its own, so a private value has no place in
// its first rows. Nothing is written.
#[test]
fn private_values_refuse_the_first_rows() {
    for arguments in [
        r#"name:"Rye",reviews:[{text:s.secret}]"#,
        r#"name:"Rye",reviews:[{text,by:s.secret===""?"Bo":"Cy"}]"#,
        r#"name:"Rye",reviews:s.secret===""?[]:[{text}]"#,
        r#"name:"Rye",reviews:[{text,at:{place:s.secret}}]"#,
        r#"name:"Rye",reviews:[{text,tags:[text,s.secret]}]"#,
    ] {
        let report = bakery_test(
            |main| main,
            arguments,
            r#"ada.sends(main.open,{text:"Good"}).refused("policy"),ada.sees(main.lines,[])"#,
        );
        assert!(report.contains("PASS"), "{arguments}: {report}");
    }
}

#[test]
fn a_handler_takes_an_instance_that_gives_less_than_it_declares() {
    let book = r#"import {handler, pattern, type InstanceRef, type PatternState, type Default} from "@commonfabric/pattern-language";
type Card = { title:string };
type State = {count:Default<number,0>};
const append = handler<{items:{piece:InstanceRef<Card>}[]}, State>((_,s)=>{s.count++;});
const read = handler<{piece:InstanceRef<Card>}, State>(({piece},s)=>{if(piece.title==="A")s.count+=10;});
export const Book = pattern((s:PatternState<State>)=>({append:append(s),read:read(s),count:s.count}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {Book} from "./book.tsx";
import {Note} from "./note.tsx";
export const nested = test("nested providers", t=>{
    const ada = t.owner("Ada");
    const note = Note({title:"A"});
    const book = Book({});
    return [
        ada.sends(book.append, {items:[{piece:note},{piece:book}]}),
        ada.sees(book.count, 1),
        ada.sends(book.read, {piece:note}),
        ada.sees(book.count, 11),
        ada.sends(book.read, {piece:book}).refused("handler"),
        ada.sees(book.count, 11)
    ];
});"#;
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("book.tsx".into(), book.into()),
            (
                "note.tsx".into(),
                include_str!("../../../../patterns/system/loom/note.tsx").into(),
            ),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    let report = run_test_plan(&plan, 0, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn handles_in_map_keys_and_nested_union_payloads_are_visited() {
    use commonfabric_core_exec::{Datum, Reference, Value, instances::visit_handles};
    use commonfabric_core_ir::{
        identity::Id,
        plan::{InterfaceId, LineageId, RefKind, TypeDef},
    };
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_workloads::PlanBuilder;
    let mut builder = PlanBuilder::new(LineageId([1; 32]));
    let interface = InterfaceId(4);
    let handle = builder.ty(TypeDef::Reference {
        kind: RefKind::Instance { interface },
    });
    let set = builder.ty(TypeDef::Set { element: handle });
    let union = builder.ty(TypeDef::Union {
        cases: [(7, set)].into(),
    });
    let optional = builder.ty(TypeDef::Optional { value: union });
    let map = builder.ty(TypeDef::Map {
        key: handle,
        value: optional,
    });
    let public = LabelDictionary::new().public();
    let key = Id::from_bytes([1; 32]);
    let value = Id::from_bytes([2; 32]);
    let reference = |id| Datum::new(Value::Reference(Reference::Handle(id)), public.clone());
    let payload = Datum::new(Value::Set(vec![reference(value)]), public.clone());
    let case = Datum::new(Value::Union { tag: 7, payload }, public.clone());
    let items = Datum::new(
        Value::Map(vec![(
            reference(key),
            Datum::new(Value::Some(case), public.clone()),
        )]),
        public.clone(),
    );
    let mut seen = vec![];
    visit_handles(&builder.finish(), map, &items, &mut |id, slot| {
        seen.push((id, slot))
    })
    .unwrap();
    assert_eq!(seen, [(key, interface), (value, interface)]);
}

#[test]
fn a_handler_stores_html_as_markdown_and_a_view_shows_it() {
    let main = r##"import {type Default, handler, htmlToMarkdown, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { text: Default<string, "">; all: Default<string, ""> };
const save = handler<{ html: string }, State>(({ html }, s) => {
  s.text = htmlToMarkdown(html);
});
const join = (pages: string[]): string => pages.map((html) => htmlToMarkdown(html)).join("|");
const saveAll = handler<{ pages: string[] }, State>(({ pages }, s) => {
  s.all = join(pages);
});
export const App = pattern((s: PatternState<State>) => ({
  text: s.text,
  all: s.all,
  save: save(s),
  saveAll: saveAll(s),
  [UI]: <div role="group" aria-label="Text">{s.text}</div>,
}));"##;
    let tests = r##"import {control, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const converts = test("converts", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sees(app.text, ""),
    ada.sends(app.save, { html: "<script>x()</script><h1>Plan</h1><p>See <a href='/a'>this</a>." }),
    ada.sees(app.text, "# Plan\n\nSee [this](/a)."),
    ada.sees(control("group", "Text").textContent, "# Plan\n\nSee [this](/a)."),
    ada.sends(app.saveAll, { pages: ["<b>a</b>", "<i>b</i>"] }),
    ada.sees(app.all, "**a**|*b*"),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_view_shows_an_optional_list_that_a_check_found_present() {
    let main = r##"import {handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { tags?: string[] };
const set = handler<{ tags?: string[] }, State>(({ tags }, s) => { s.tags = tags; });
export const App = pattern((s: PatternState<State>) => ({
  set: set(s),
  [UI]: <div role="group" aria-label="Tags">{s.tags ? <ul>{s.tags.map((tag) => <li>{tag};</li>)}</ul> : <p>none</p>}</div>,
}));"##;
    let tests = r##"import {control, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const shows = test("shows", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sees(control("group", "Tags").textContent, "none"),
    ada.sends(app.set, { tags: ["a", "b"] }),
    ada.sees(control("group", "Tags").textContent, "a;b;"),
    ada.sends(app.set, {}),
    ada.sees(control("group", "Tags").textContent, "none"),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_loop_reads_what_its_last_round_assigned() {
    let main = r##"import {type Default, handler, pattern, type PatternState} from "@commonfabric/pattern-language";
type State = { out: Default<string, ""> };
const next = (text: string): string | undefined => text === "" ? undefined : text.slice(1);
const run = (text: string): string => {
  let rest = next(text);
  if (rest === undefined) return "nothing";
  let longest = rest;
  let out = "";
  for (const word of ["x", "yyy", "zz"]) {
    out += rest === undefined ? "-" : rest + ".";
    rest = rest === undefined ? rest : next(rest);
    if (word.length > longest.length) longest = word;
  }
  let last = next(text);
  if (last === undefined) return "nothing";
  for (const letter of ["v", "w"]) {
    out += last + ",";
    last = letter;
  }
  let mode: "first" | "rest" = "first";
  for (const letter of ["x", "y", "z"]) {
    out += mode === "first" ? letter : "," + letter;
    mode = "rest";
  }
  return out + longest;
};
const go = handler<{ text: string }, State>(({ text }, s) => { s.out = run(text); });
export const App = pattern((s: PatternState<State>) => ({ out: s.out, go: go(s) }));"##;
    let tests = r##"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const loops = test("loops", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.go, { text: "" }),
    ada.sees(app.out, "nothing"),
    ada.sends(app.go, { text: "ab" }),
    ada.sees(app.out, "b..-b,v,x,y,zyyy"),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_handler_reads_a_mail_message_and_stores_its_parts() {
    let main = r##"import {decode, type Default, handler, parseMail, pattern, type PatternState} from "@commonfabric/pattern-language";
interface Letter { from: string; subject: string; text: string; sent?: Temporal.Instant; file?: Uint8Array; name: string }
type State = { letters: Default<Letter[], []>; problems: Default<string, ""> };
const receive = handler<{ raw: string }, State>(({ raw }, s) => {
  const mail = parseMail(new TextEncoder().encode(raw));
  const file = mail.attachments[0];
  const sent = decode<Temporal.Instant>(mail.date ?? "");
  s.letters.push({
    from: mail.from[0]?.address ?? "",
    subject: mail.subject ?? "",
    text: mail.text ?? "",
    sent: sent.status === "fulfilled" ? sent.value : undefined,
    file: file?.content,
    name: file?.filename ?? "",
  });
  s.problems = mail.problems.join(" ");
});
export const App = pattern((s: PatternState<State>) => ({
  shown: s.letters.map((l) => `${l.from}|${l.subject}|${l.text}|${l.sent?.epochMilliseconds ?? 0}|${l.name}|${l.file?.length ?? 0}`).join(";"),
  problems: s.problems,
  receive: receive(s),
}));"##;
    let tests = r##"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const reads = test("reads", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.receive, { raw: "From: Ann <ann@example.com>\nSubject: =?utf-8?Q?Gr=C3=BC=C3=9Fe?=\nDate: 1 Jan 1970 00:00:01 +0000\nContent-Type: multipart/mixed; boundary=b\n\n--b\n\nHello\n--b\nContent-Type: application/pdf; name=a.pdf\nContent-Transfer-Encoding: base64\n\nJVBERg==\n--b--\n" }),
    ada.sees(app.shown, "ann@example.com|Gr\u00fc\u00dfe|Hello|1000|a.pdf|4"),
    ada.sees(app.problems, ""),
    ada.sends(app.receive, { raw: "Subject\n\n" }),
    ada.sees(app.problems, "A line among the headers is not a header."),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_view_calls_a_generic_function_with_several_type_arguments() {
    let main = r##"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string | null; count: number }[], []> };
function test<T>(value: T): string { return value ? "yes" : "no"; }
const add = handler<{ name: string | null; count: number }, State>(({ name, count }, s) => { s.items.push({ name, count }); });
export const App = pattern((s: PatternState<State>) => ({
  add: add(s),
  size: test<string | null>(null) + test<number>(s.items.length),
  lines: s.items.map((item) => test<string | null>(item.name) + test<number>(item.count)),
  [UI]: <ul>{s.items.map((item) => <li>{test<string | null>(item.name)} {test<number>(item.count)}</li>)}</ul>,
}));"##;
    let tests = r##"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const shows = test("shows", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sees(app.size, "nono"),
    ada.sends(app.add, { name: null, count: 1 }),
    ada.sends(app.add, { name: "a", count: 0 }),
    ada.sees(app.size, "noyes"),
    ada.sees(app.lines, ["noyes", "yesno"]),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_button_sends_the_optional_fields_of_an_event() {
    let main = r##"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Item = { name: string; size?: number };
type State = { items: Default<Item[], []>; got: Default<string, ""> };
const add = handler<Item, State>(({ name, size }, s) => { s.items.push({ name, size }); });
const pick = handler<Item, State>(({ name, size }, s) => { s.got = name + (size === undefined ? "" : String(size)); });
export const App = pattern((s: PatternState<State>) => {
  const send = pick(s);
  return {
    add: add(s),
    got: s.got,
    [UI]: <div>
      <button onClick={() => send({ name: "constant ", size: 3 })}>Constant</button>
      <button onClick={() => send({ name: "missing" })}>Missing</button>
      {s.items.map((item) => <button onClick={() => send({ name: item.name, size: item.size })}>{"Item " + item.name}</button>)}
    </div>,
  };
});"##;
    let tests = r##"import {button, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const sends = test("sends", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.add, { name: "fig", size: 4 }),
    ada.sends(app.add, { name: "plum" }),
    ada.presses(button("Constant")),
    ada.sees(app.got, "constant 3"),
    ada.presses(button("Missing")),
    ada.sees(app.got, "missing"),
    ada.presses(button("Item fig")),
    ada.sees(app.got, "fig4"),
    ada.presses(button("Item plum")),
    ada.sees(app.got, "plum"),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_button_sends_a_draft_that_only_its_author_reads() {
    let main = r##"import {type CurrentPrincipal, type Confidential, type Default, handler, pattern, type PatternState, type PerSession, UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
type State = { note: Default<string, "">; draft: PerSession<Private<Default<string, "">>> };
const edit = handler<{ value: string }, State>(({ value }, s) => { s.draft = value; });
const post = handler<{ parts: { text: string }[] }, State>(({ parts }, s) => {
  for (const part of parts) s.note = part.text;
});
const copy = handler<void, State>((_, s) => { s.note = s.draft; });
export const App = pattern((s: PatternState<State>) => {
  const send = post(s);
  return {
    note: s.note,
    [UI]: <div>
      <input aria-label="Draft" value={s.draft} onInput={edit(s)} />
      <button onClick={() => send({ parts: [{ text: s.draft }] })}>Post</button>
      <button onClick={copy(s)}>Copy</button>
    </div>,
  };
});"##;
    let tests = r##"import {button, field, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const posts = test("posts", t => {
  const ada = t.owner("Ada"), ben = t.writer("Ben");
  const app = App({});
  return [
    ada.fills(field("Draft"), "plum"),
    ada.presses(button("Copy")).refused("policy"),
    ada.presses(button("Post")),
    ben.sees(app.note, "plum"),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Trimming keeps the writer's name. Typing the same text changes the byline.
#[test]
fn a_page_checks_who_typed_the_trimmed_text_it_shows() {
    let main = r#"import {handler, pattern, UI, type AuthoredByCurrentUser,
  type Default, type PatternState, type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type State = {
  body: AuthoredByCurrentUser<WriteAuthorizedBy<Default<string, "">, typeof write>>;
};
const write = handler<{value:string}, State>(({value}, s) => { s.body = value.trim(); });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <input aria-label="Note" onInput={write(s)}/>
    <cf-author role="note" aria-label="Writer" $value={s.body}/>
    <span role="note" aria-label="Body">{s.body}</span>
  </div>,
}));"#;
    let test = r#"import {control, field, test} from "@commonfabric/pattern-language/test";
import Note from "./main.tsx";
export const claim = test("who typed the note", t => {
  const ada = t.owner("Ada"), ben = t.writer("Ben");
  const page = Note({});
  return [
    ada.sees(control("note", "Writer").textContent, "Unknown author"),
    ada.fills(field("Note"), "  plum  "),
    ben.sees(control("note", "Body").textContent, "plum"),
    ada.sees(control("note", "Writer").textContent, "You"),
    ben.sees(control("note", "Writer").textContent, name => name !== "You" && name !== "Unknown author"),
    ben.fills(field("Note"), "plum"),
    ada.sees(control("note", "Body").textContent, "plum"),
    ben.sees(control("note", "Writer").textContent, "You"),
    ada.sees(control("note", "Writer").textContent, name => name !== "You" && name !== "Unknown author"),
  ];
});"#;
    let report = list_test(main, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Ada wrote the note. Ben sends its text on with a button, and the server knows
/// only that Ben sent it.
#[test]
fn a_text_that_a_person_sends_on_names_that_person() {
    let main = r##"import {handler, pattern, principalOf, UI, type Principal, type AuthoredByCurrentUser, type Default, type PatternState, type WriteAuthorizedBy} from "@commonfabric/pattern-language";
interface Note { text: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof add>> }
type State = { notes: Default<Note[], []> };
const add = handler<{ text: string }, State>(({ text }, s) => { s.notes.push({ text }); });
export const App = pattern((s: PatternState<State>, ctx) => {
  const send = add(s);
  const first = s.notes.at(0)?.text ?? "";
  const same = (a?: Principal, b?: Principal) => a !== undefined && a === b;
  return {
    add: send,
    first,
    own: s.notes.map((note) => same(principalOf(note.text, "authored-by"), ctx.viewer)),
    [UI]: <button onClick={() => send({ text: first })}>Repeat</button>,
  };
});"##;
    let tests = r##"import {button, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const repeats = test("repeats", t => {
  const ada = t.owner("Ada"), ben = t.writer("Ben");
  const app = App({});
  return [
    ada.sends(app.add, { text: "plum" }),
    ada.presses(button("Repeat")),
    ben.presses(button("Repeat")),
    ada.sees(app.own, [true, true, false]),
    ben.sees(app.own, [false, false, true]),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The page shows the items that a private field selects, so what it shows of an
/// item is private too. The press of a button in it is the person's own event.
#[test]
fn a_button_in_a_private_list_leaves_the_fields_that_it_sets_usable() {
    let main = r##"import {type CurrentPrincipal, type Confidential, type Default, handler, pattern, type PatternState, type PerSession, UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
type Item = { n: number; note: string };
type State = {
  items: Default<Item[], []>;
  shown: PerSession<Private<Default<number, 9>>>;
  chosen: PerSession<Private<Default<number, 0>>>;
  draft: PerSession<Private<Default<string, "">>>;
};
const add = handler<{ n: number }, State>(({ n }, s) => { s.items.push({ n, note: "" }); });
const choose = handler<{ n: number }, State>(({ n }, s) => { s.chosen = n; s.draft = ""; });
const post = handler<{ n: number; note: string }, State>(({ n, note }, s) => {
  for (const item of s.items) if (item.n === n) item.note = note;
  s.draft = "";
});
export const App = pattern((s: PatternState<State>) => {
  const open = choose(s);
  return {
    add: add(s),
    post: post(s),
    notes: s.items.map((item) => item.note),
    [UI]: <ul>
      {s.items.filter((item) => item.n < s.shown).map((item) => (
        <li><button onClick={() => open({ n: item.n })}>Open</button></li>
      ))}
    </ul>,
  };
});"##;
    let tests = r##"import {button, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const comments = test("comments", t => {
  const ada = t.owner("Ada"), ben = t.writer("Ben");
  const app = App({});
  return [
    ada.sends(app.add, { n: 1 }),
    ada.presses(button("Open")),
    ada.sends(app.post, { n: 1, note: "plum" }),
    ben.sees(app.notes, ["plum"]),
  ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

fn compile_list(source: &str, tests: &str) -> commonfabric_core_ir::pattern_test::TestPlan {
    compile_test_bundle(&CompileRequest {
        entry: "main.test.tsx".into(),
        modules: [
            ("main.test.tsx".into(), tests.into()),
            ("main.tsx".into(), source.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap()
}

fn list_test(source: &str, tests: &str) -> commonfabric_core_workloads::pattern_test::Report {
    run_test_plan(&compile_list(source, tests), 42, None)
}

#[test]
fn a_pressed_button_composes_its_arguments_from_displayed_text() {
    let source = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
type State={name:string, saved:string};
const save=handler<{first:string,last:string},State>((e,s)=>{s.saved+=e.first+e.last;});
export const Page=pattern((s:PatternState<State>)=>({
    saved:s.saved,
    [UI]:<div>
        <button onClick={()=>save(s)({first:"["+s.name,last:s.name+"]"})}>Save</button>
        <span>{s.name}</span>
    </div>
}));"#;
    let test = r#"import {button,test} from "@commonfabric/pattern-language/test";
import {Page} from "./main.tsx";
export const capture=test("keeps both sides of a join",t=>{
    const ada=t.owner("Ada");
    const page=Page({name:"Room", saved:""});
    return [
        ada.presses(button("Save",page)),
        ada.sees(page.saved,"[RoomRoom]"),
        ada.presses(button("Save",page), {at:[0.25,0.75]}),
        ada.sees(page.saved,"[RoomRoom][RoomRoom]"),
    ];
});"#;
    let report = list_test(source, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_nested_export_preserves_the_selected_row_handle() {
    let main = r#"import {type Default, handler, pattern, type PatternState, type PerSpace} from "@commonfabric/pattern-language";
interface Item { title:string }
type State={items:PerSpace<Default<Item[],[]>>; chosen:PerSpace<Default<string,"">>};
const add=handler<{title:string},State>((e,s)=>{s.items.push({title:e.title});});
const choose=handler<{item:Item},State>((e,s)=>{
  const current=s.items.find(r=>r===e.item);
  if(current===undefined) throw new Error("Missing item");
  s.chosen=current.title;
});
function entry(row:Item) {return {title:row.title,meta:{address:row}};}
export const Board=pattern((s:PatternState<State>)=>({
  add:add(s), choose:choose(s), chosen:s.chosen,
  listing:s.items.map(r=>entry(r)).toSorted((a,b)=>a.title < b.title ? -1 : 1)
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {Board} from "./main.tsx";
export const selection=test("passes a nested handle to a verb",t=>{
    const ada=t.owner("Ada");
    const board=Board({});
    return [ada.sends(board.add,{title:"one"}),ada.sends(board.add,{title:"two"}),
        ada.sends(board.choose,({read})=>({item:read(board.listing)[1].meta.address})),
        ada.sees(board.chosen,"two")];
});"#;
    let report = list_test(main, test);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn an_event_arrow_sends_what_the_person_entered_with_the_shown_value() {
    let main = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Item { title: string }
type State = { round: Default<number, 47>; items: Default<Item[], []> };
const add = handler<{ round: number; text: string }, State>((e, s) => {
  s.items.push({ title: `${e.round} ${e.text}` });
});
const rename = handler<{ item: Item; title: string }, State>((e, s) => {
  const row = s.items.find((r) => r === e.item);
  if (row !== undefined) row.title = e.title;
});
const next = handler<void, State>((_, s) => { s.round = s.round + 1; });
export default pattern((s: PatternState<State>) => {
  const send = add(s);
  const name = rename(s);
  return {
    items: s.items.map((item) => ({ title: item.title })),
    [UI]: <main>
      <button onClick={next(s)}>Next</button>
      <cf-message-input aria-label="Note" buttonText="Pin"
        oncf-send={(e) => send({ round: s.round, text: e.message })} />
      <ul>{s.items.map((item) => <li>
        <input aria-label={`Name ${item.title}`} onChange={(e) => name({ item, title: e.value })} />
      </li>)}</ul>
    </main>,
  };
});"#;
    let tests = r#"import {button, control, test} from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const joined = test("joined", t => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.fills(control("textbox", "Note"), "fig"),
    ada.presses(control("textbox", "Note")),
    ada.presses(button("Next")),
    ada.fills(control("textbox", "Note"), "pear"),
    ada.presses(control("textbox", "Note")),
    ada.sees(page.items, [{ title: "47 fig" }, { title: "48 pear" }]),
    ada.fills(control("textbox", "Name 48 pear"), "plum"),
    ada.sees(page.items, [{ title: "47 fig" }, { title: "plum" }]),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_press_at_a_place_differs_from_one_with_the_keyboard() {
    let main = r#"import {type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI} from "@commonfabric/pattern-language";
type State = {
  log: Default<string, "">; pins: Default<number, 0>; folds: Default<number, 0>;
  kept: TrustedActionWrite<Default<string, "">, typeof keep, "Keep", "Map">;
};
const pin = handler<{ x?: number; y?: number }, Pick<State, "log">>((e, s) => {
  s.log = e.x === undefined ? "no place" : `${e.x} ${e.y ?? 0}`;
});
const down = handler<{ fractionX?: number }, Pick<State, "pins">>((e, s) => { s.pins = e.fractionX ?? 0; });
const fold = handler<void, Pick<State, "folds">>((_, s) => { s.folds = s.folds + 1; });
const keep = handler<{ fractionX?: number; fractionY?: number }, Pick<State, "kept" | "log">>((e, s) => {
  s.kept = e.fractionX === undefined ? "no place" : `${e.fractionX} ${e.fractionY ?? 0}`;
});
export default pattern((s: PatternState<State>) => {
  const put = pin(s);
  const save = keep(s);
  return {
    log: s.log,
    pins: s.pins,
    folds: s.folds,
    kept: s.kept,
    [UI]: <main>
      <button aria-label="Map" onPointerDown={down(s)}
        onClick={(e) => put({ x: e.fractionX, y: e.fractionY })} />
      <cf-collapsible oncf-toggle={fold(s)}>
        <button slot="trigger" aria-label="Fold" onPointerDown={down(s)}
          onClick={(e) => put({ x: e.fractionX, y: e.fractionY })} />
      </cf-collapsible>
      <section data-ui-pattern="Map" data-ui-event-integrity="Map">
        <button data-ui-action="Keep" discloses={[s.log]} onPointerDown={down(s)}
          onClick={save}>Keep</button>
        <p>{s.log}</p>
      </section>
    </main>,
  };
});"#;
    let tests = r#"import {button, test} from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const places = test("places", t => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.presses(button("Map"), { at: [0.25, 0.75] }),
    ada.sees(page.log, "0.25 0.75"),
    ada.sees(page.pins, 0.25),
    ada.presses(button("Map")),
    ada.sees(page.log, "no place"),
    ada.sees(page.pins, 0.25),
  ];
});
export const trigger = test("a trigger", t => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.presses(button("Fold"), { at: [0.5, 0.125] }),
    ada.sees(page.log, "0.5 0.125"),
    ada.sees(page.pins, 0.5),
    ada.sees(page.folds, 1),
  ];
});
export const reviewed = test("a reviewed button", t => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.presses(button("Keep"), { at: [0.5, 0.25] }),
    ada.sees(page.kept, "0.5 0.25"),
    ada.sees(page.pins, 0.5),
    ada.presses(button("Keep")),
    ada.sees(page.kept, "no place"),
    ada.sees(page.pins, 0.5),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");

    // A component sends no place, so the step does not pass without one.
    let native = r#"<button data-ui-action="Keep" discloses={[s.log]} onPointerDown={down(s)}
          onClick={save}>Keep</button>"#;
    let component = r#"<cf-button data-ui-action="Keep" discloses={[s.log]}
          onClick={() => save({})}>Keep</cf-button>"#;
    // A chip draws its remove button itself.
    let chip = r#"<cf-chip label="Keep" removable oncf-remove={fold(s)} />"#;
    let chip = format!("{native}{chip}");
    let removed = tests.replace(r#"button("Keep")"#, r#"button("Remove Keep")"#);
    assert!(main.contains(native));
    for (element, tests) in [(component, tests), (chip.as_str(), removed.as_str())] {
        let report = list_test(&main.replace(native, element), tests);
        let message = "`at` needs a native element";
        assert!(report.to_string().contains(message), "{report}");
    }
}

#[test]
fn array_inputs_render_in_order_and_the_pressed_item_supplies_its_argument() {
    let main = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { labels: Default<string[], []>; scores: number[]; chosen: Default<string, ""> };
const choose = handler<{ label: string }, State>((e, s) => {
  s.chosen = e.label;
  s.labels = [e.label];
});
export default pattern((s: PatternState<State>) => {
  const pick = choose(s);
  return { chosen: s.chosen, [UI]: <main>
    <div role="group" aria-label="Names">{s.labels.map(label =>
      <button onClick={() => pick({ label })}>{label}</button>)}</div>
    <div role="group" aria-label="Scores">{s.scores.map(score => <p>{score}</p>)}</div>
  </main> };
});"#;
    let tests = r#"import {button, control, test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const empty = test("empty", t => {
  const ada = t.owner("Ada");
  const list = List({ scores: [] });
  return [
    ada.sees(control("group", "Names").textContent, ""),
    ada.sees(control("group", "Scores").textContent, ""),
  ];
});
export const items = test("items", t => {
  const ada = t.owner("Ada");
  const list = List({ labels: ["Fig", "Pear", "Fig"], scores: [37, 42] });
  return [
    ada.sees(control("group", "Names").textContent, "FigPearFig"),
    ada.sees(control("group", "Scores").textContent, "3742"),
    ada.presses(button("Pear")),
    ada.sees(list.chosen, "Pear"),
    ada.sees(control("group", "Names").textContent, "Pear"),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn hidden_text_is_shown_but_names_no_control_and_a_drawing_gives_its_name() {
    let main = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { shut: Default<boolean, false>; chosen: Default<string, ""> };
const choose = handler<{ name: string }, State>((e, s) => {
  s.chosen = e.name;
  s.shut = true;
});
export default pattern((s: PatternState<State>) => {
  const pick = choose(s);
  return { chosen: s.chosen, [UI]: <main>
    <p role="note"><span aria-hidden="true">*</span>3 loads</p>
    <button aria-label="" onClick={() => pick({ name: "add" })}><b aria-hidden>+</b>Add</button>
    <button onClick={() => pick({ name: "delete" })}>
      <svg role="img" aria-label="Delete"><circle r="4"/></svg>
    </button>
    <div aria-hidden={s.shut}><button onClick={() => pick({ name: "in" })}><i aria-label=" ">In</i>side</button></div>
    <div role="group"><a href="/milk" aria-label="Milk"> </a>3 loads of milk</div>
  </main> };
});"#;
    let tests = r#"import {button, control, test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const names = test("names", t => {
  const ada = t.owner("Ada");
  const list = List({});
  return [
    ada.sees(control("note", "3 loads").textContent, "*3 loads"),
    ada.sees(button("Inside").count, 1),
    ada.sees(control("group", "3 loads of milk").count, 1),
    ada.presses(button("Add")),
    ada.sees(list.chosen, "add"),
    ada.presses(button("Delete")),
    ada.sees(list.chosen, "delete"),
    ada.sees(button("Inside").count, 0),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_drawing_follows_data_and_gives_its_computed_name() {
    let main = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Dot { name: string; x: number; color: string }
type State = { dots: Default<Dot[], []>; chosen: Default<string, ""> };
const choose = handler<{ name: string }, State>((e, s) => {
  s.chosen = e.name;
  s.dots.push({ name: e.name, x: s.dots.length, color: "red" });
});
export default pattern((s: PatternState<State>) => {
  const pick = choose(s);
  return { chosen: s.chosen, [UI]: <main>
    <button onClick={() => pick({ name: "b" })}>
      <svg role="img" aria-label={`Add to ${s.dots.length}`} viewBox={`0 0 ${s.dots.length + 1} 1`}>
        {s.dots.map((dot) => <circle cx={dot.x} r={dot.name === s.chosen ? 2 : 1} fill={dot.color} aria-label={dot.name}/>)}
        {s.chosen !== "" && <g>{s.dots.length > 1 ? <ellipse rx="1"/> : <path d={`M${s.dots.length} 0`}/>}</g>}
      </svg>
    </button>
  </main> };
});"#;
    let tests = r#"import {button, test} from "@commonfabric/pattern-language/test";
import Dots from "./main.tsx";
export const drawing = test("drawing", t => {
  const ada = t.owner("Ada");
  const dots = Dots({ dots: [{ name: "a", x: 0, color: "blue" }] });
  return [
    ada.presses(button("Add to 1")),
    ada.sees(dots.chosen, "b"),
    ada.sees(button("Add to 1").count, 0),
    ada.presses(button("Add to 2")),
    ada.sees(button("Add to 3").count, 1),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn arrays_keep_their_membership_label_on_the_selected_branch_even_when_empty() {
    let main = r#"import {type Confidential, type Default, myRole, pattern, type PatternState,
  type Principal, type UserRole, UI} from "@commonfabric/pattern-language";
type State = {
  staff: Principal[];
  names: Confidential<Default<string[], []>, readonly [UserRole<"staff">]>;
};
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <div role="group" aria-label="Names">
    {myRole() === "writer" && <section>{s.names.map(name => <p>{name}</p>)}</section>}
  </div>
</main> }));"#;
    let tests = r#"import {control, test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const roles = test("roles", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const lin = t.reader("Lin");
  const list = List({ staff: [sam], names: [] });
  return [
    lin.sees(control("group", "Names").textContent, ""),
    sam.sees(control("group", "Names").textContent, ""),
  ];
});"#;
    let populated = tests.replace("names: []", r#"names: ["Fig"]"#).replace(
        r#"sam.sees(control("group", "Names").textContent, "")"#,
        r#"sam.sees(control("group", "Names").textContent, "Fig")"#,
    );
    let active = main.replace(r#"myRole() === "writer""#, r#"myRole() === "reader""#);
    for source in [tests, &populated] {
        let report = list_test(main, source);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
        let report = list_test(&active, source);
        assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
        let failure = report.tests[0].failure.as_ref().unwrap();
        assert!(failure.step.starts_with("lin.sees"), "{report}");
        assert_eq!(failure.detail, "projection refused: Refused", "{report}");
    }
}

const FAILURES: &str = r#"import {type Default, handler, isUnavailable, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
type State = {
  orders: Default<Order[], []>;
  tags: Default<string[], []>;
  strict: Default<boolean, false>;
  picked: Default<string, "none">;
};
const price = (order: Order): number => {
  if (order.loaves < 0) throw new Error("negative");
  return order.loaves * 3;
};
const first = (tag: string): string => {
  if (tag === "") throw new Error("empty");
  return tag.slice(0, 1);
};
const longest = (tags: string[]): string => {
  let best = "";
  for (const tag of tags) if (first(tag) !== "" && tag.length > best.length) best = tag;
  return best;
};
const check = (strict: boolean, tags: string[]): void => {
  if (strict && tags.length > 1) throw new Error("too many");
};
const add = handler<Order, State>((order, s) => { s.orders.push(order); });
const tag = handler<{ text: string }, State>(({ text }, s) => { s.tags = [...s.tags, text]; });
const limit = handler<{ strict: boolean }, State>(({ strict }, s) => { s.strict = strict; });
const pick = handler<{ first: string }, State>(({ first }, s) => { s.picked = first; });
export default pattern((s: PatternState<State>) => {
  check(s.strict, s.tags);
  const latest = first(s.tags.at(-1) ?? "none");
  const choose = pick(s);
  return { add: add(s), tag: tag(s), limit: limit(s), latest, count: s.tags.length, [UI]: <main>
    <p role="status" aria-label="Count">{s.tags.length}</p>
    <p role="status" aria-label="Latest">{latest}</p>
    <p role="status" aria-label="Text">{`latest: ${latest}`}</p>
    <p role="status" aria-label="Guarded">{isUnavailable(latest) ? "unreadable" : latest}</p>
    <p role="status" aria-label="Choice">{latest === "n" ? "none" : "some"}</p>
    <p role="status" aria-label="Unread">{s.tags.length > 9 && latest === "n" ? "many" : "few"}</p>
    {latest !== "n" && <p role="status" aria-label="Region">shown</p>}
    <p role="status" aria-label="Firsts">{s.tags.map(tag => first(tag)).join(",")}</p>
    <p role="status" aria-label="Each">{s.tags.map(tag => { const one = first(tag); return isUnavailable(one) ? "?" : one; }).join(",")}</p>
    <p role="status" aria-label="Longest">{longest(s.tags)}</p>
    <p role="status" aria-label="Total">{s.orders.reduce((sum, order) => sum + price(order), 0)}</p>
    <p role="status" aria-label="Dear">{s.orders.filter(order => price(order) > 5).length}</p>
    <ul>{s.orders.map(order => <li>
      <b role="status" aria-label={`Name ${order.name}`}>{order.name}</b>
      <i role="status" aria-label={`Price ${order.name}`}>{price(order)}</i>
    </li>)}</ul>
    <p role="status" aria-label="Picked">{s.picked}</p>
    <ul>{s.tags.map(tag => <button aria-label={`Pick ${tag}`} onClick={() => choose({ first: first(tag) })}>Pick</button>)}</ul>
  </main> };
});"#;

/// Runs one test over the pattern above, whose values fail for an empty tag
/// or a negative number of loaves.
fn failures(steps: &str) -> commonfabric_core_workloads::pattern_test::Report {
    let tests = r#"import {button, control, test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const run = test("run", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [STEPS];
});"#;
    list_test(FAILURES, &tests.replace("STEPS", steps))
}

#[test]
fn a_failed_value_shows_nothing_and_leaves_the_rest_of_its_view() {
    let report = failures(
        r#"ada.sees(control("status", "Latest").textContent, "n"), ada.lacks(control("status", "Region")),
    ada.sends(app.tag, { text: "fig" }),
    ada.sees(control("status", "Latest").textContent, "f"),
    ada.sees(control("status", "Text").textContent, "latest: f"),
    ada.sees(control("status", "Guarded").textContent, "f"),
    ada.sees(control("status", "Choice").textContent, "some"),
    ada.sees(control("status", "Region").textContent, "shown"),
    ada.sees(control("status", "Firsts").textContent, "f"),
    ada.sees(control("status", "Longest").textContent, "fig"),
    ada.sends(app.tag, { text: "" }),
    ada.sees(control("status", "Count").textContent, "2"), ada.sees(app.count, 2),
    ada.sees(control("status", "Latest").textContent, ""),
    ada.sees(control("status", "Text").textContent, ""),
    ada.sees(control("status", "Guarded").textContent, "unreadable"),
    ada.sees(control("status", "Choice").textContent, ""),
    ada.sees(control("status", "Unread").textContent, "few"), ada.lacks(control("status", "Region")),
    ada.sees(control("status", "Firsts").textContent, ""),
    ada.sees(control("status", "Each").textContent, "f,?"),
    ada.sees(control("status", "Longest").textContent, ""),
    ada.sends(app.tag, { text: "pear" }),
    ada.sees(control("status", "Latest").textContent, "p"),
    ada.sees(control("status", "Region").textContent, "shown")"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_failed_value_of_one_row_leaves_the_other_rows() {
    let report = failures(
        r#"ada.sends(app.add, { name: "Ada", loaves: 2 }),
    ada.sees(control("status", "Total").textContent, "6"),
    ada.sees(control("status", "Dear").textContent, "1"),
    ada.sends(app.add, { name: "Bo", loaves: -1 }),
    ada.sends(app.add, { name: "Cy", loaves: 1 }),
    ada.sees(control("status", "Price Ada").textContent, "6"),
    ada.sees(control("status", "Price Cy").textContent, "3"),
    ada.sees(control("status", "Name Bo").textContent, "Bo"),
    ada.sees(control("status", "Price Bo").textContent, ""),
    ada.sees(control("status", "Total").textContent, ""),
    ada.sees(control("status", "Dear").textContent, "")"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A failure makes unavailable what the failed computation could have changed,
/// and nothing that it only read.
#[test]
fn a_failed_value_takes_along_only_what_it_could_have_changed() {
    let report = list_test(
        r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
type State = { tags: Default<string[], []>; orders: Default<Order[], []>; title: Default<string, "x"> };
const first = (tag: string): string => {
  if (tag === "") throw new Error("empty");
  return tag.slice(0, 1);
};
const price = (order: Order): number => {
  if (order.loaves < 0) throw new Error("negative");
  return order.loaves * 3;
};
const fill = (box: { list: string[] }, title: string): number => {
  const list = box.list;
  list.push("draft");
  first(title);
  list.push(title);
  return list.length;
};
const filled = (tags: string[], title: string): string => {
  const list = [...tags];
  const count = fill({ list }, title);
  return `${count} ${list.length}`;
};
const total = (orders: Order[]): number => {
  let sum = 0;
  for (const order of orders) sum += price(order);
  return sum;
};
const initials = (tags: string[]): string => {
  const out: string[] = [];
  for (const tag of tags) out.push(first(tag));
  return out.join("");
};
const kind = (tags: string[]): string => {
  for (const tag of tags) {
    if (first(tag) === "z") return "last";
  }
  return "other";
};
const mode = (tags: string[]): string => {
  let mode = "plain";
  if (tags.length > 0) mode = first(tags.at(0) ?? "");
  return mode;
};
const add = handler<Order, State>((order, s) => { s.orders.push(order); });
const tag = handler<{ text: string }, State>(({ text }, s) => { s.tags = [...s.tags, text]; });
const name = handler<{ title: string }, State>(({ title }, s) => { s.title = title; });
export default pattern((s: PatternState<State>) => {
  const open = s.orders.filter((o) => o.name !== "");
  const kept = s.tags.filter((t) => t !== "-");
  return { add: add(s), tag: tag(s), name: name(s), count: s.tags.length, firsts: s.tags.map((t) => first(t)), [UI]: <main>
    <p role="status" aria-label="Filled">{filled(s.tags, s.title)}</p>
    <p role="status" aria-label="Total">{total(open)}</p>
    <p role="status" aria-label="Open">{open.length}</p>
    <p role="status" aria-label="Initials">{initials(kept)}</p>
    <p role="status" aria-label="Kept">{kept.length}</p>
    <p role="status" aria-label="Kind">{kind(s.tags)}</p>
    <p role="status" aria-label="Mode">{mode(s.tags)}</p>
    <p role="status" aria-label="Count">{s.tags.length}</p>
    <ul>{s.orders.map((o) => ({ name: o.name, cost: price(o) })).filter((r) => r.name !== "x").map((r) => <li>
      <b role="status" aria-label={`Name ${r.name}`}>{r.name}</b>
      <i role="status" aria-label={`Cost ${r.name}`}>{r.cost}</i>
    </li>)}</ul>
  </main> };
});"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const good = test("good", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.tag, { text: "zed" }), a.sends(p.add, { name: "Rye", loaves: 2 }),
  a.sees(control("status", "Filled").textContent, "3 3"),
  a.sees(control("status", "Total").textContent, "6"), a.sees(control("status", "Open").textContent, "1"),
  a.sees(control("status", "Initials").textContent, "z"),
  a.sees(control("status", "Kept").textContent, "1"),
  a.sees(control("status", "Kind").textContent, "last"),
  a.sees(control("status", "Mode").textContent, "z"),
  a.sees(p.firsts, ["z"]), a.sees(control("status", "Cost Rye").textContent, "6") ]; });
export const partial = test("partial", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.tag, { text: "zed" }), a.sends(p.name, { title: "" }),
  a.sees(control("status", "Count").textContent, "1"),
  a.sees(control("status", "Filled").textContent, "") ]; });
export const read = test("read", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.add, { name: "Rye", loaves: 2 }), a.sends(p.add, { name: "Oat", loaves: -1 }),
  a.sees(control("status", "Total").textContent, ""),
  a.sees(control("status", "Open").textContent, "2") ]; });
export const lists = test("lists", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.tag, { text: "fig" }), a.sends(p.tag, { text: "" }),
  a.sees(p.count, 2),
  a.sees(control("status", "Initials").textContent, ""),
  a.sees(control("status", "Kept").textContent, "2"),
  a.sees(control("status", "Kind").textContent, ""),
  a.sees(control("status", "Mode").textContent, "f") ]; });
export const mode = test("mode", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sees(control("status", "Mode").textContent, "plain"),
  a.sends(p.tag, { text: "" }),
  a.sees(control("status", "Mode").textContent, ""),
  a.sees(control("status", "Count").textContent, "1") ]; });
export const stages = test("stages", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.add, { name: "Rye", loaves: 2 }), a.sends(p.add, { name: "Oat", loaves: -1 }),
  a.sees(control("status", "Cost Rye").textContent, "6"),
  a.sees(control("status", "Name Oat").textContent, "Oat"),
  a.sees(control("status", "Cost Oat").textContent, "") ]; });"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A check for one row gives no value, so no field of that row has one.
#[test]
fn a_failed_check_of_one_row_leaves_the_other_rows() {
    let report = list_test(
        r#"import { type Default, isUnavailable, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
const check = (loaves: number): void => {
  if (loaves < 0) throw new Error("negative");
};
export default pattern((s: PatternState<{ orders: Default<Order[], []> }>) => {
  const shown = s.orders.map((o) => { check(o.loaves); return { name: o.name, twice: o.loaves * 2 }; });
  return {
    shown,
    [UI]: <main>
      <p role="status" aria-label="Count">{s.orders.length}</p>
      <ul>{s.orders.map((o) => { check(o.loaves); return <li>
        <b role="status" aria-label="Name">{o.name}</b>
        <b role="status" aria-label={`Twice ${o.name}`}>{o.loaves * 2}</b>
      </li>; })}</ul>
      <ol>{shown.map((o) => <li><b role="status" aria-label={`Shown ${o.name}`}>{isUnavailable(o.twice) ? "?" : `${o.twice}`}</b></li>)}</ol>
      <div role="group" aria-label="All">{s.orders.map((o) => { check(o.loaves); return <i>{o.name} {o.loaves * 2}, </i>; })}</div>
      <div role="group" aria-label="Guards">{shown.map((o) => <i>{isUnavailable(o.twice) ? "?" : `${o.twice}`}</i>)}</div>
    </main>,
  };
});"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const local = test("a row", (t) => {
  const a = t.owner("Ada");
  const p = App({ orders: [{ name: "Rye", loaves: 2 }, { name: "Oat", loaves: -1 }, { name: "Bun", loaves: 3 }] });
  return [
    a.sees(control("status", "Count").textContent, "3"),
    a.sees(control("status", "Twice Rye").textContent, "4"), a.sees(control("status", "Twice Bun").textContent, "6"),
    a.sees(control("status", "Shown Rye").textContent, "4"), a.sees(control("status", "Shown Bun").textContent, "6"),
    a.sees(control("group", "All").textContent, "Rye 4,  , Bun 6, "), a.sees(control("group", "Guards").textContent, "4?6"),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_failed_value_in_a_conditional_leaves_the_values_beside_it() {
    let report = list_test(
        r#"import { type Default, isUnavailable, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
type State = { limit: number; name: string; orders: Default<Order[], []> };
const priced = (n: number): number => { if (n < 0) throw new Error("negative"); return n * 2; };
export default pattern((s: PatternState<State>) => {
  const both = { price: priced(s.limit), name: s.name };
  return { [UI]: <main>
    <div role="group" aria-label="One">{s.name !== "" ? <p>{`${s.name}!`}:{isUnavailable(priced(s.limit)) ? "?" : "ok"}:{priced(s.limit)}</p> : null}</div>
    <div role="group" aria-label="Two">{s.name !== "" ? <p>{s.name.length}{s.name.length > 0 ? <b>{`${s.name}!`}{priced(s.limit)}</b> : null}</p> : null}</div>
    <div role="group" aria-label="Guard">{s.name !== "" ? <p>{isUnavailable(priced(s.limit)) ? "?" : priced(s.limit)}</p> : null}</div>
    <div role="group" aria-label="Rows">{s.orders.map((o) => <p>{o.name}{o.name !== "" ? <b>{o.name}{priced(o.loaves)}</b> : null}</p>)}</div>
    <div role="group" aria-label="Object">{both.name}:{both.price}:{isUnavailable(both) ? "?" : "ok"}</div>
  </main> };
});"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const good = test("good", (t) => {
  const a = t.owner("Ada");
  const p = App({ limit: 2, name: "N", orders: [{ name: "a", loaves: 1 }, { name: "b", loaves: -1 }] });
  return [
    a.sees(control("group", "One").textContent, "N!:ok:4"), a.sees(control("group", "Two").textContent, "1N!4"),
    a.sees(control("group", "Rows").textContent, "aa2bb"), a.sees(control("group", "Object").textContent, "N:4:ok"),
    a.sees(control("group", "Guard").textContent, "4"),
  ];
});
export const bad = test("bad", (t) => {
  const a = t.owner("Ada");
  const p = App({ limit: -2, name: "N", orders: [{ name: "a", loaves: 1 }, { name: "b", loaves: -1 }] });
  return [
    a.sees(control("group", "One").textContent, "N!:?:"), a.sees(control("group", "Two").textContent, "1N!"),
    a.sees(control("group", "Rows").textContent, "aa2bb"), a.sees(control("group", "Object").textContent, "N::?"),
    a.sees(control("group", "Guard").textContent, "?"),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_function_that_guards_its_argument_runs_with_a_failed_one() {
    let report = list_test(
        r#"import { type Available, type Default, isUnavailable, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State = { size: number; sizes: Default<{ size: number }[], []> };
const checked = (n: number): number => { if (n < 0) throw new Error("negative"); return n; };
const shown = (n: Available<number>): string => isUnavailable(n) ? "?" : `${n}`;
const framed = (n: Available<number>, open: boolean): string => open ? `[${shown(n)}]` : "";
const second = (n: number, text: string): string => n > 100 ? "large" : text;
const constant = (_n: number): string => "same";
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <p role="status" aria-label="Direct">{shown(checked(s.size))}</p>
    <p role="status" aria-label="Nested">{framed(checked(s.size), true)}</p>
    <p role="status" aria-label="Unguarded">{second(checked(s.size), "text")}</p>
    <p role="status" aria-label="Unused">{constant(checked(s.size))}</p>
    <div role="group" aria-label="Rows">{s.sizes.map((row) => <i>{shown(checked(row.size))}</i>)}</div>
  </main>,
}));"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const good = test("good", (t) => {
  const a = t.owner("Ada");
  const p = App({ size: 3, sizes: [{ size: 1 }, { size: -1 }, { size: 2 }] });
  return [
    a.sees(control("status", "Direct").textContent, "3"), a.sees(control("status", "Nested").textContent, "[3]"),
    a.sees(control("status", "Unguarded").textContent, "text"), a.sees(control("status", "Unused").textContent, "same"),
    a.sees(control("group", "Rows").textContent, "1?2"),
  ];
});
export const bad = test("bad", (t) => {
  const a = t.owner("Ada");
  const p = App({ size: -3 });
  return [
    a.sees(control("status", "Direct").textContent, "?"), a.sees(control("status", "Nested").textContent, "[?]"),
    a.sees(control("status", "Unguarded").textContent, ""), a.sees(control("status", "Unused").textContent, ""),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_row_whose_check_could_not_decide_shows_nothing() {
    let report = list_test(
        r#"import { type Default, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
const checked = (n: number): number => { if (n < 0) throw new Error("negative"); return n; };
const add = (to: string[], word: string): void => { to.push(word); };
export default pattern((s: PatternState<{ orders: Default<Order[], []> }>) => ({
  [UI]: <main>
    <div role="group" aria-label="Orders">{s.orders.map((o) => {
      const words = ["small"];
      if (checked(o.loaves) > 5) { add(words, "large"); } else if (checked(o.loaves) === 0) { throw new Error("none"); }
      return <i>{o.name} {words.length}, </i>;
    })}</div>
    <div role="group" aria-label="Sizes">{s.orders.map((o) => {
      const words = ["small"];
      if (checked(o.loaves) > 5) { add(words, "large"); }
      return <i>{o.name} {words.length}, </i>;
    })}</div>
  </main>,
}));"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const local = test("rows", (t) => {
  const a = t.owner("Ada");
  const p = App({ orders: [{ name: "Rye", loaves: 9 }, { name: "Oat", loaves: -1 }, { name: "Nut", loaves: 0 }, { name: "Bun", loaves: 1 }] });
  return [
    a.sees(control("group", "Sizes").textContent, "Rye 2, Oat , Nut 1, Bun 1, "),
    a.sees(control("group", "Orders").textContent, "Rye 2,  ,  , Bun 1, "),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_failed_style_address_or_picture_shows_nothing() {
    let report = list_test(
        r#"import { type BlobRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State = { size: number; picture?: BlobRef };
const checked = (n: number): number => { if (n < 0) throw new Error("negative"); return n; };
const shown = (picture: BlobRef | undefined, n: number): BlobRef | undefined => { checked(n); return picture; };
export default pattern((s: PatternState<State>) => {
  return { [UI]: <main>
    <p role="status" aria-label="Styled" style={{ width: `${checked(s.size)}px` }}>text</p>
    <p role="status" aria-label="Whole" style={`width: ${checked(s.size)}px`}>text</p>
    <a href={`https://example.org/${checked(s.size)}`}>link</a>
    <cf-file name="Loaf" src={shown(s.picture, s.size)} />
  </main> };
});"#,
        r#"import { control, mockFile, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const good = test("good", (t) => {
  const a = t.owner("Ada");
  const p = App({ size: 3, picture: mockFile("image/png", "loaf") });
  return [
    a.sees(control("status", "Styled").textContent, "text"), a.sees(control("status", "Whole").textContent, "text"),
    a.sees(control("link", "link").textContent, "link"),
  ];
});
export const bad = test("bad", (t) => {
  const a = t.owner("Ada");
  const p = App({ size: -3, picture: mockFile("image/png", "loaf") });
  return [
    a.sees(control("status", "Styled").textContent, "text"), a.sees(control("status", "Whole").textContent, "text"),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_text_that_is_not_json_leaves_the_rest_of_the_view() {
    let report = list_test(
        r#"import { type Default, handler, isUnavailable, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Page = { title: string; count: number };
type State = { text: Default<string, "{\"title\":\"Rye\",\"count\":2}"> };
const read = (text: string): Page => {
  const page: Page = JSON.parse(text);
  return page;
};
const set = handler<{ text: string }, State>(({ text }, s) => { s.text = text; });
export default pattern((s: PatternState<State>) => {
  const page = read(s.text);
  return { set: set(s), [UI]: <main>
    <p role="status" aria-label="Length">{s.text.length}</p>
    <p role="status" aria-label="Title">{page.title}</p>
    <p role="status" aria-label="State">{isUnavailable(page) ? "bad" : "good"}</p>
  </main> };
});"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const json = test("json", (t) => {
  const a = t.owner("Ada");
  const p = App({});
  return [
    a.sees(control("status", "Title").textContent, "Rye"), a.sees(control("status", "State").textContent, "good"),
    a.sends(p.set, { text: "{\"title\":\"Rye\"}" }),
    a.sees(control("status", "Length").textContent, "15"), a.sees(control("status", "Title").textContent, ""),
    a.sees(control("status", "State").textContent, "bad"),
    a.sends(p.set, { text: "nonsense" }), a.sees(control("status", "State").textContent, "bad"),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_failed_check_refuses_the_view() {
    let report = failures(
        r#"ada.sends(app.limit, { strict: true }), ada.sends(app.tag, { text: "fig" }),
    ada.sees(control("status", "Count").textContent, "1"),
    ada.sends(app.tag, { text: "pear" }), ada.sees(control("status", "Count").textContent, "2")"#,
    );
    let failure = report.tests[0].failure.as_ref().unwrap();
    assert!(failure.step.contains(r#""2""#), "{report}");
    assert_eq!(failure.detail, "projection refused: Refused", "{report}");
}

#[test]
fn a_press_that_sends_a_failed_value_is_refused() {
    let report = failures(
        r#"ada.sends(app.tag, { text: "fig" }), ada.sends(app.tag, { text: "" }),
    ada.presses(button("Pick fig")), ada.sees(control("status", "Picked").textContent, "f"),
    ada.presses(button("Pick"))"#,
    );
    let failure = report.tests[0].failure.as_ref().unwrap();
    assert_eq!(failure.step, r#"ada.presses(button("Pick"))"#, "{report}");
    assert!(failure.detail.starts_with("refused invalid"), "{report}");
}

#[test]
fn dependent_array_input_supplies_the_root_count_before_the_list_renders() {
    use commonfabric_core_ir::plan::*;
    let source = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{ labels: string[] }>) => ({
  [UI]: <main>
    <div role="group" aria-label="Count">{["placeholder"].length}</div>
    {s.labels.map(label => <p>{label}</p>)}
  </main>
}));"#;
    let tests = r#"import {control, test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const items = test("items", t => {
  const ada = t.owner("Ada");
  const list = List({ labels: ["Fig", "Pear"] });
  return [
    ada.sees(control("group", "Count").textContent, "2"),
    ada.sees(control("p", "").all.textContent, ["Fig", "Pear"]),
  ];
});"#;
    // Exercise the nested query form directly. Replace the placeholder
    // array with the list query, leaving its length as the displayed count.
    let mut test_plan = compile_list(source, tests);
    let artifact = test_plan
        .patterns
        .values_mut()
        .next()
        .unwrap()
        .plans
        .last_mut()
        .unwrap();
    let mut full = decode_plan(&[artifact.bytes.as_slice(), &artifact.debug].concat()).unwrap();
    let plan = &mut full.executable;
    let list = plan
        .views
        .values()
        .find(|v| v.template.is_none())
        .unwrap()
        .clone();
    let root = plan
        .views
        .values_mut()
        .find(|v| v.template.is_some())
        .unwrap();
    root.inputs.extend(list.inputs.clone());
    let parent = plan.queries.get_mut(&root.query).unwrap();
    parent.inputs.extend(list.inputs);
    let Operator::ApplyWithArguments { function, .. } = parent.nodes[0].operator else {
        panic!("expected a root projection")
    };
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array {
        element: list.row_type,
    });
    let reader = &mut plan.functions[function.0 as usize];
    reader.effects.reads.queries.insert(list.query);
    let placeholder = reader
        .body
        .instructions
        .iter_mut()
        .find(|i| matches!(i.operation, Operation::ArrayNew { .. }))
        .unwrap();
    *placeholder = Instruction {
        result: Some(array),
        operation: Operation::Query {
            query: list.query,
            arguments: vec![],
            cardinality: Cardinality::Many,
        },
    };
    artifact.bytes = encode_executable(plan).unwrap();
    artifact.debug = encode_plan(&full).unwrap().split_off(artifact.bytes.len());
    let report = run_test_plan(&test_plan, 42, None);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_stored_field_can_hold_null_beside_every_kind_of_value() {
    let main = r#"import {type Default, handler, pattern, type PatternState} from "@commonfabric/pattern-language";
interface Task { title: string }
interface Row {
    only: null;
    count: number | null;
    either: "a" | "b" | null;
    list: (string | null)[];
    record: { note: string | null } | null;
    task: Task | null;
}
type State = { tasks: Task[]; rows: Row[]; starts: Default<{ title: string; due: string | null; rank?: number | null }[], [{ title: "one", due: null }, { title: "two", due: "today", rank: null }]> };
const fill = handler<{ full: boolean }, State>(({ full }, s) => {
    s.rows.push(full
        ? { only: null, count: 0, either: "b", list: ["", null], record: { note: null }, task: s.tasks.at(0) ?? null }
        : { only: null, count: null, either: null, list: [], record: null, task: null });
});
const empty = handler<void, State>((_, s) => {
    for (const row of s.rows) {
        row.count = null;
        row.record = null;
        row.task = null;
    }
});
export const App = pattern((s: PatternState<State>) => ({
    fill: fill(s),
    empty: empty(s),
    seen: s.rows.map((row) => ({
        only: row.only === null,
        count: row.count === null ? "null" : `${row.count}`,
        either: row.either === null ? "null" : row.either,
        list: row.list.map((item) => item === null),
        record: row.record === null ? "null" : row.record.note === null ? "no note" : row.record.note,
        task: row.task === null ? "null" : row.task.title,
    })),
    starts: s.starts.map((row) => `${row.title} ${row.due === null} ${row.rank === null} ${row.rank === undefined}`),
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const kinds = test("each kind of value", (t) => {
    const ada = t.owner("Ada");
    const app = App({ tasks: [{ title: "task" }], rows: [] });
    return [
        ada.sees(app.starts, ["one true false true", "two false true false"]),
        ada.sends(app.fill, { full: false }),
        ada.sees(app.seen, [{ only: true, count: "null", either: "null", list: [], record: "null", task: "null" }]),
        ada.sends(app.empty, undefined),
        ada.sends(app.fill, { full: true }),
        ada.sees(app.seen, [
            { only: true, count: "null", either: "null", list: [], record: "null", task: "null" },
            { only: true, count: "0", either: "b", list: [false, true], record: "no note", task: "task" },
        ]),
        ada.sends(app.empty, undefined),
        ada.sees(app.seen, [
            { only: true, count: "null", either: "null", list: [], record: "null", task: "null" },
            { only: true, count: "null", either: "b", list: [false, true], record: "null", task: "null" },
        ]),
    ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_response_can_hold_null() {
    let main = r#"import {fetchJson, pattern, type PatternState} from "@commonfabric/pattern-language";
type Issue = { title: string; closed_at?: string | null; owner: { name: string } | null; rank: number | "none" | null };
export const App = pattern((s: PatternState<{ path: string }>) => {
    const issues = fetchJson<Issue[]>({ url: s.path });
    const none: Issue[] = [];
    return {
        seen: (issues.result ?? none).map((i) => ({
            closed: i.closed_at === undefined ? "absent" : i.closed_at === null ? "null" : i.closed_at,
            owner: i.owner === null ? "null" : i.owner.name,
            rank: i.rank === null ? "null" : `${i.rank}`,
        })),
        error: issues.error ?? "",
    };
});"#;
    let tests = r#"import {mock, test, wait} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const response = test("null in a response", (t) => {
    const ada = t.owner("Ada");
    const app = App({ path: "/issues" });
    return [
        mock("http", { ok: '[{"title":"a","owner":null,"rank":null},{"title":"b","closed_at":null,"owner":{"name":"Bo"},"rank":2},{"title":"c","closed_at":"today","owner":null,"rank":"none"}]' }),
        ada.sees(app.seen, []),
        wait(1),
        ada.sees(app.error, ""),
        ada.sees(app.seen, [
            { closed: "absent", owner: "null", rank: "null" },
            { closed: "null", owner: "Bo", rank: "2" },
            { closed: "today", owner: "null", rank: "none" },
        ]),
    ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_field_can_have_null_as_its_default() {
    let main = r#"import {type Default, handler, pattern, type PatternState} from "@commonfabric/pattern-language";
interface Task { title: string; due: Default<string | null, null>; list: Default<string | null, "inbox"> }
type State = { tasks: Default<Task[], []>; chosen: Default<string | null, null>; only: Default<null, null> };
const add = handler<{ title: string }, State>(({ title }, s) => {
    s.tasks.push({ title });
});
const choose = handler<{ title: string | null }, State>(({ title }, s) => {
    s.chosen = title;
});
export const App = pattern((s: PatternState<State>) => ({
    add: add(s),
    choose: choose(s),
    tasks: s.tasks,
    chosen: s.chosen,
    only: s.only,
    label: s.chosen === null ? "nothing chosen" : s.chosen,
}));"#;
    let tests = r##"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const defaults = test("a missing value reads as null", (t) => {
    const ada = t.owner("Ada");
    const app = App({});
    return [
        ada.sees(app.chosen, null),
        ada.sees(app.only, null),
        ada.sees(app.label, "nothing chosen"),
        ada.sends(app.add, { title: "a" }),
        ada.sees(app.tasks, [{ title: "a", due: null, list: "inbox" }]),
        ada.sends(app.choose, { title: "a" }),
        ada.sees(app.label, "a"),
        ada.sends(app.choose, { title: null }),
        ada.sees(app.chosen, null),
    ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_stored_field_keeps_absent_null_and_a_value_apart() {
    let main = r#"import {handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Issue { title: string; closed_at?: string | null }
interface Day { name: string; date?: string | null }
type State = { issues: Issue[]; days: Day[] };
type Received = { title: string; closed_at?: string | null };
const receive = handler<{ text: string }, State>(({ text }, s) => {
    const issues: Received[] = JSON.parse(text);
    for (const issue of issues) s.issues.push(issue);
});
const change = handler<{ title: string; to?: string | null }, State>(({ title, to }, s) => {
    const issue = s.issues.find((i) => i.title === title);
    if (issue !== undefined) issue.closed_at = to;
});
const byTitle = (a: Issue, b: Issue) => a.title < b.title ? -1 : 1;
export const App = pattern((s: PatternState<State>) => {
    const dates = [...new Set(s.issues.map((i) => i.closed_at))];
    const titles = (rows: readonly Issue[]): string => rows.map((i) => i.title).join(" ");
    return {
        receive: receive(s),
        change: change(s),
        seen: {
            absent: titles(s.issues.filter((i) => i.closed_at === undefined)),
            empty: titles(s.issues.filter((i) => i.closed_at === null)),
            dated: titles(s.issues.filter((i) => i.closed_at === "2026-01-02")),
            open: titles(s.issues.filter((i) => i.closed_at !== "2026-01-02")),
            distinct: dates.length,
        },
        issues: s.issues,
        groups: dates.map((date) => ({
            date: date === undefined ? "absent" : date === null ? "null" : date,
            count: s.issues.filter((i) => i.closed_at === date).length,
        })),
        joined: s.issues.toSorted(byTitle).map((i) => ({
            title: i.title,
            day: s.days.find((d) => d.date === i.closed_at)?.name ?? "none",
        })),
        [UI]: <ul>{s.issues.map((i) => <li>{i.title}:{i.closed_at}</li>)}</ul>,
    };
});"#;
    let tests = r##"import {control, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const stored = test("three values stay apart", (t) => {
    const ada = t.owner("Ada");
    const app = App({
        issues: [],
        days: [{ name: "never" }, { name: "open", date: null }, { name: "Friday", date: "2026-01-02" }],
    });
    return [
        ada.sends(app.receive, { text: '[{"title":"a"},{"title":"b","closed_at":null},{"title":"c","closed_at":"2026-01-02"},{"title":"d","closed_at":null}]' }),
        ada.sees(app.seen, { absent: "a", empty: "b d", dated: "c", open: "a b d", distinct: 3 }),
        ada.sees(app.issues, [
            { title: "a", closed_at: undefined },
            { title: "b", closed_at: null },
            { title: "c", closed_at: "2026-01-02" },
            { title: "d", closed_at: null },
        ]),
        ada.sees(app.issues, (issues) => issues.filter((i) => i.closed_at === null).length === 2),
        // The two guards leave a text in either order.
        ada.sees(app.issues, (issues) => issues.map((i) => i.closed_at).filter((date) => date !== undefined && date !== null && date.length === 10).length === 1),
        ada.sees(app.issues, (issues) => issues.map((i) => i.closed_at).filter((date) => date !== null && date !== undefined && date.length === 10).length === 1),
        ada.sees(app.joined, [
            { title: "a", day: "never" },
            { title: "b", day: "open" },
            { title: "c", day: "Friday" },
            { title: "d", day: "open" },
        ]),
        ada.sees(app.groups, [{ date: "absent", count: 1 }, { date: "null", count: 2 }, { date: "2026-01-02", count: 1 }]),
        ada.sends(app.change, { title: "a", to: null }),
        ada.sees(app.seen, { absent: "", empty: "a b d", distinct: 2 }),
        ada.sends(app.change, { title: "c" }),
        ada.sees(app.seen, { absent: "c", empty: "a b d", dated: "", distinct: 2 }),
        ada.sends(app.change, { title: "b", to: "2026-01-02" }),
        ada.sees(app.seen, { absent: "c", empty: "a d", dated: "b", distinct: 3 }),
    ];
});"##;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");

    // An expectation tells the three apart too.
    for (stated, stored, message) in [
        ("undefined", "null", "stated undefined, read null"),
        ("null", "undefined", "stated null, read undefined"),
        (
            "null",
            r#""2026-01-02""#,
            r#"stated null, read "2026-01-02""#,
        ),
    ] {
        let tests = format!(
            r##"import {{test}} from "@commonfabric/pattern-language/test";
import {{App}} from "./main.tsx";
export const wrong = test("a wrong expectation", (t) => {{
    const ada = t.owner("Ada");
    const app = App({{ issues: [{{ title: "a", closed_at: {stored} }}], days: [] }});
    return [ada.sees(app.issues, [{{ title: "a", closed_at: {stated} }}])];
}});"##
        );
        let report = list_test(main, &tests).to_string();
        assert!(report.contains(message), "{report}");
    }
}

#[test]
fn null_decides_outputs_views_filters_and_row_helpers() {
    let main = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Item { name: string }
type State = { items: Item[]; text: Default<string, ""> };
type Order = { closed: string | null };
type Note = { text: string; reply: string | null };
const note = (t: string): string | null => t === "" ? null : t;
const word = (t: string | null): string => t === null ? "none" : t;
const mark = (m: "open" | "done" | null): string => m === null ? "-" : m;
const reply = (n: Note | null): string => n === null ? "no note" : n.reply === null ? "null" : n.reply;
const first = (xs: readonly Item[]): Item | null => {
    for (const x of xs) { if (x.name === "a") return x; }
    return null;
};
const write = handler<{ text: string }, State>(({ text }, s) => { s.text = text; s.items.push({ name: text }); });
export const App = pattern((s: PatternState<State>) => {
    const text = note(s.text);
    const send = write(s);
    const order: Order = JSON.parse(s.text === "" ? '{"closed":null}' : '{"closed":"now"}');
    return {
        write: send,
        seen: {
        direct: note(s.text) === null ? "none" : "some",
        literal: word(null),
        word: word(s.text === "" ? null : s.text),
        mark: mark(s.text === "" ? null : "open"),
        reply: reply(s.text === "" ? null : { text: "b", reply: null }),
        closed: order.closed !== null,
        row: first(s.items) === null ? "none" : "some",
        named: s.items.filter((i) => (i.name === "b" ? null : i.name) !== null).length,
        },
        [UI]: <div>
            <button disabled={note(s.text) === null} onClick={() => send({ text: "c" })}>{text === null ? "empty" : text}</button>
        </div>,
    };
});"#;
    let tests = r#"import {button, test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
export const nulls = test("null decides outputs and views", (t) => {
    const ada = t.owner("Ada");
    const app = App({ items: [] });
    return [
        ada.sees(app.seen, { direct: "none", literal: "none", word: "none", mark: "-", reply: "no note", closed: false, row: "none", named: 0 }),
        ada.sends(app.write, { text: "b" }),
        ada.sees(app.seen, { direct: "some", literal: "none", word: "b", mark: "open", reply: "null", closed: true, row: "none", named: 0 }),
        ada.presses(button("b", app)),
        ada.sees(app.seen, { word: "c", named: 1 }),
        ada.sends(app.write, { text: "a" }),
        ada.sees(app.seen, { row: "some", named: 2 }),
    ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_listing_leaves_out_the_rows_a_member_may_not_see() {
    let main = r#"import {type AllowListingSkip, type Confidential, type CurrentPrincipal,
  type Default, handler, listWithSkip, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Review { text: string; stars: number }
interface State { reviews: AllowListingSkip<Confidential<Default<Review[], []>, Own>> }
const add = handler<Review, State>(({text, stars}, s) => { s.reviews.push({text, stars}); });
export default pattern((s: PatternState<State>) => {
  const all = s.reviews;
  return {
    add: add(s),
    [UI]: <ul>{SOURCE.map(r => <li role="note" aria-label="Review">{r.text}</li>)}</ul>,
  };
});"#;
    let tests = r#"import {control, test} from "@commonfabric/pattern-language/test";
import Reviews from "./main.tsx";
export const own = test("own", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Reviews({});
  return [
    ada.sends(app.add, {text: "Dry", stars: 2}),
    ada.sends(app.add, {text: "Fresh", stars: 5}),
    ben.sends(app.add, {text: "Stale", stars: 1}),
    ada.sees(control("note", "Review").all.textContent, ["Dry", "Fresh"]),
    ben.sees(control("note", "Review").all.textContent, ["Stale"]),
  ];
});"#;
    for (source, ada, ben) in [
        ("", r#"["Dry", "Fresh"]"#, r#"["Stale"]"#),
        (".toReversed()", r#"["Fresh", "Dry"]"#, r#"["Stale"]"#),
        (
            ".toSorted((a, b) => b.stars - a.stars)",
            r#"["Fresh", "Dry"]"#,
            r#"["Stale"]"#,
        ),
        (".filter(r => r.stars > 2)", r#"["Fresh"]"#, "[]"),
        // Ben's later row does not take the last place in Ada's window.
        (".slice(-1)", r#"["Fresh"]"#, r#"["Stale"]"#),
    ] {
        let source = format!("listWithSkip(s.reviews){source}");
        let tests = tests
            .replace(r#"["Dry", "Fresh"]"#, ada)
            .replace(r#"["Stale"]"#, ben);
        let report = list_test(&main.replace("SOURCE", &source), &tests);
        assert_eq!(report.kind, ResultKind::Passed, "{source}: {report}");
    }
    // Permission alone omits nothing. A window ahead of the request and a
    // callback that reads the collection need every row, so a withheld one
    // refuses the list.
    for source in [
        "s.reviews",
        "listWithSkip(s.reviews.slice(-3))",
        "listWithSkip(s.reviews).filter(() => s.reviews.length > 0)",
        "listWithSkip(s.reviews).filter(r => s.reviews.every(o => o.stars <= r.stars))",
        "listWithSkip(all).filter(r => all.indexOf(r) >= 0)",
    ] {
        let report = list_test(&main.replace("SOURCE", source), tests);
        assert_eq!(report.kind, ResultKind::TestFailed, "{source}: {report}");
        let failure = report.tests[0].failure.as_ref().unwrap();
        assert!(failure.step.starts_with("ada.sees"), "{source}: {report}");
        assert_eq!(
            failure.detail, "projection refused: Refused",
            "{source}: {report}"
        );
    }
}

/// Runs steps of Ada, who installs the pattern, and Ben over a note that only
/// the person who stored it may read. `written` counts the writes for everybody.
fn note_test(arguments: &str, steps: &str) -> Report {
    let main = r#"import {type Confidential, type CurrentPrincipal, type Default,
  handler, pattern, type PatternState} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Line { text: string }
interface State {
  note: Confidential<Default<string, "">, Own>;
  lines: Confidential<Default<Line[], []>, Own>;
  written: Default<number, 0>;
}
const write = handler<Line, State>(({text}, s) => { s.note = text; s.written = s.written + 1; });
const add = handler<Line, State>(({text}, s) => { s.lines.push({text}); s.written = s.written + 1; });
const count = handler<void, State>((_, s) => { s.written = s.written + 1; });
export default pattern((s: PatternState<State>) => ({
  write: write(s), add: add(s), count: count(s), note: s.note, written: s.written,
  lines: s.lines.map(line => ({text: line.text})),
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const own = test("own", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = App(ARGUMENTS);
  return [STEPS];
});"#;
    let tests = tests
        .replace("ARGUMENTS", arguments)
        .replace("STEPS", steps);
    list_test(main, &tests)
}

#[test]
fn a_private_field_belongs_to_the_person_who_wrote_it_last() {
    let report = note_test(
        "{}",
        r#"ben.sees(app.note, ""),
        ada.sends(app.write, {text: "One"}),
        ada.sends(app.write, {text: "Two"}),
        ben.sends(app.count, undefined),
        ada.sees(app.note, "Two"),
        ben.sees(app.written, 3),
        ben.sends(app.write, {text: "Three"}),
        ben.sees(app.note, "Three"),
        ada.sees(app.written, 4)"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Each step before the last one passes. The last one asks for a value that
/// another person stored.
#[test]
fn a_member_does_not_read_what_another_one_stored_in_a_private_place() {
    for (arguments, steps) in [
        (
            "{}",
            r#"ada.sends(app.write, {text: "One"}), ada.sees(app.note, "One"),
            ben.sees(app.note, "One")"#,
        ),
        (
            "{}",
            r#"ada.sends(app.write, {text: "One"}), ben.sends(app.write, {text: "Two"}),
            ben.sees(app.note, "Two"), ada.sees(app.note, "Two")"#,
        ),
        (
            "{}",
            r#"ada.sends(app.add, {text: "One"}), ada.sees(app.lines, [{text: "One"}]),
            ben.sees(app.lines, [{text: "One"}])"#,
        ),
        // Ada gave the first values when she installed the pattern.
        (
            r#"{note: "One"}"#,
            r#"ada.sees(app.note, "One"), ben.sees(app.note, "One")"#,
        ),
        (
            r#"{lines: [{text: "One"}]}"#,
            r#"ada.sees(app.lines, [{text: "One"}]), ben.sees(app.lines, [{text: "One"}])"#,
        ),
    ] {
        let report = note_test(arguments, steps);
        assert_eq!(report.kind, ResultKind::TestFailed, "{steps}: {report}");
        let failure = report.tests[0].failure.as_ref().unwrap();
        assert!(steps.ends_with(&failure.step), "{steps}: {report}");
    }
}

/// A missing role input has its declared default. The supplied note and the
/// reference both belong to Ada, who installed them.
#[test]
fn an_installer_can_give_a_private_reference_and_a_note_with_a_default_roster() {
    let board = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
export const Board = pattern((s: PatternState<{revision: number}>) => ({revision: s.revision}));"#;
    let main = r#"import {pattern, type AnyOf, type Confidential, type CurrentPrincipal,
  type Default, type InstanceRef, type PatternState, type Principal,
  type UserRole} from "@commonfabric/pattern-language";
type Me = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
type Readers = readonly [AnyOf<readonly [Me, UserRole<"staff">]>];
interface State {
  board: Confidential<InstanceRef<{revision: number}>, readonly [Me]>;
  staff: Default<Principal[], []>;
  note: Confidential<string, Readers>;
}
export const App = pattern((s: PatternState<State>) => ({
  note: s.note,
  revision: s.board.revision,
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./main.tsx";
import {Board} from "./board.ts";
export const own = test("installer", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const board = Board({revision: 7});
  const app = App({board, note: "One"});
  return [ada.sees(app.note, "One"), ada.sees(app.revision, 7), STEP];
});"#;
    for step in [r#"ben.sees(app.note, "One")"#, "ben.sees(app.revision, 7)"] {
        let plan = compile_test_bundle(&CompileRequest {
            entry: "main.test.tsx".into(),
            modules: [
                ("main.test.tsx".into(), tests.replace("STEP", step)),
                ("main.tsx".into(), main.into()),
                ("board.ts".into(), board.into()),
            ]
            .into(),
            lock: None,
            lock_mode: LockMode::Init,
            edits: Default::default(),
            limits: Default::default(),
        })
        .unwrap();
        let report = run_test_plan(&plan, 42, None);
        assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
        assert_eq!(
            report.tests[0].failure.as_ref().unwrap().step,
            step,
            "{report}"
        );
    }
}

/// The last step asks for a value that Ada's event gave the note.
#[test]
fn a_created_instance_keeps_private_what_it_got() {
    let main = r#"import {type Confidential, type CurrentPrincipal, type Default, handler,
  type InstanceRef, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Card { title: string; wish: string }
export const Note = pattern((s: PatternState<{title: string; wish: Confidential<string, Own>}>) => ({
  title: s.title, wish: s.wish, [UI]: <p>{s.title}</p>,
}));
interface State { cards: Default<{ card: InstanceRef<Card> }[], []> }
const make = handler<void, State>((_, s) => {
  const card: InstanceRef<Card> = Note({title: "New", wish: "Rye"});
  s.cards.push({card});
});
export default pattern((s: PatternState<State>) => ({
  make: make(s), titles: s.cards.map(row => row.card.title),
  wishes: s.cards.map(row => row.card.wish),
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const own = test("own", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = App({});
  return [
    ada.sends(app.make, undefined),
    ada.sees(app.wishes, ["Rye"]),
    ben.sees(app.titles, ["New"]),
    ben.sees(app.wishes, ["Rye"]),
  ];
});"#;
    let report = list_test(main, tests);
    assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
    let failure = report.tests[0].failure.as_ref().unwrap();
    assert_eq!(failure.step, r#"ben.sees(app.wishes, ["Rye"])"#, "{report}");
}

/// Two rules in sequence: a posted review is summarized by an agent run, and
/// the settled run files its summary. Neither internal event is a test step.
const REVIEWS: &str = r#"import {agent, handler, once, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type Review = { text: string };
type State = { reviews: Default<Review[], []>; queued: Default<{ text: string }[], []>; filed: Default<{ line: string }[], []> };
const post = handler<{ text: string }, State>(({ text }, s) => { s.reviews.push({ text }); });
const queue = handler<{ text: string }, State>(({ text }, s) => { s.queued.push({ text }); });
const file = handler<{ line: string }, State>(({ line }, s) => { s.filed.push({ line }); });
export default pattern((s: PatternState<State>) => {
  const queueReview = queue(s);
  const fileLine = file(s);
  return {
    post: post(s), queueReview, fileLine, queued: s.queued, filed: s.filed,
    sent: s.reviews.map(review => once(queueReview, { text: review.text })),
    runs: s.queued.map(item => {
      const run = agent<{ line: string }>({ prompt: ["Summarize", item.text] });
      const done = once(fileLine, run.result !== undefined ? { line: run.result.line } : undefined);
      return { pending: run.pending, error: run.error, done: done.pending };
    }),
  };
});"#;

#[test]
fn a_pipeline_of_rules_runs_without_sending_its_internal_events() {
    let tests = r#"import {mock, test, wait} from "@commonfabric/pattern-language/test";
import Reviews from "./main.tsx";
export const pipeline = test("files a summary of each review", t => {
  const ada = t.owner("Ada");
  const app = Reviews({});
  return [
    mock("harness", { ok: '{"line":"good crumb"}' }),
    ada.sends(app.post, { text: "The crumb was good." }),
    ada.sees(app.queued, [{ text: "The crumb was good." }]),
    ada.sees(app.runs, [{ pending: true, done: true }]),
    wait({ seconds: 1 }),
    ada.sees(app.runs, [{ pending: false, done: false }]),
    ada.sees(app.filed, [{ line: "good crumb" }]),
  ];
});"#;
    let report = list_test(REVIEWS, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");

    let unsent = REVIEWS.replace(
        "once(queueReview, { text: review.text })",
        "({ pending: review.text === \"\" })",
    );
    let report = list_test(&unsent, tests);
    assert_eq!(report.kind, ResultKind::TestFailed, "{report}");
    let step = &report.tests[0].failure.as_ref().unwrap().step;
    assert!(step.contains("app.queued"), "{report}");
}

/// Runs `steps` against `body`, which exports what the steps name.
fn rule_test(handlers: &str, body: &str, steps: &str) -> Report {
    rule_test_with("", handlers, body, steps)
}

/// `actors` declares more of them.
fn rule_test_with(actors: &str, handlers: &str, body: &str, steps: &str) -> Report {
    let source = format!(
        r#"import {{agent, handler, once, pattern, type Default, type PatternState, type PerUser}} from "@commonfabric/pattern-language";
type State = {{ items: Default<{{ name: string }}[], []>; copies: Default<{{ name: string }}[], []>; done: Default<{{ name: string }}[], []> }};
const add = handler<{{ name: string }}, State>(({{ name }}, s) => {{ s.items.push({{ name }}); }});
{handlers}
export default pattern((s: PatternState<State>) => {{
  const addItem = add(s);
  {body}
}});"#
    );
    let tests = format!(
        r#"import {{mock, test, wait}} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {{
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  {actors}
  const app = Rules({{}});
  return [{steps}];
}});"#
    );
    list_test(&source, &tests)
}

const COPY: &str = r#"const copy = handler<{ name: string }, State>(({ name }, s) => { s.copies.push({ name }); });
const finish = handler<{ name: string }, State>(({ name }, s) => { s.done.push({ name }); });
const addMany = handler<{ names: string[] }, State>(({ names }, s) => {
  for (const name of names) s.items.push({ name });
});"#;

#[test]
fn an_event_is_sent_once_for_each_row() {
    let report = rule_test(
        COPY,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: s.items.map(item => once(copyItem, { name: item.name })) };"#,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ben.sends(app.addItem, { name: "plum" }),
    ada.sends(app.addItem, { name: "pear" }),
    wait({ hours: 1 }),
    ben.sees(app.copies, [{ name: "fig" }, { name: "plum" }, { name: "pear" }]),
    ada.sees(app.sent, rows => rows.every(row => !row.pending))"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A call that names no type for its result reads `true` once its event ran, or
/// the boolean that the handler returned. Without a value it reads no result, if
/// the handler could have returned a boolean.
#[test]
fn a_call_can_leave_out_the_type_of_a_result() {
    for (returned, result) in [
        ("s.copies.length", ", result: true"),
        ("name", ", result: true"),
        ("false", ", result: false"),
        ("s.copies.length > 0 ? false : undefined", ", result: false"),
        ("s.copies.length > 1 ? false : undefined", ""),
        ("s.copies.length > 0 ? true : undefined", ", result: true"),
        ("name === \"fig\" ? false : name", ", result: false"),
        ("name === \"plum\" ? false : name", ", result: true"),
        (
            "name === \"plum\" ? false : s.copies.find(copy => copy.name === \"plum\")?.name",
            "",
        ),
    ] {
        let handlers = format!(
            r#"const copy = handler<{{ name: string }}, State>(({{ name }}, s) => {{ s.copies.push({{ name }}); return {returned}; }});"#
        );
        let steps = format!(
            r#"ada.sends(app.addItem, {{ name: "fig" }}),
    ada.sees(app.copies, [{{ name: "fig" }}]),
    ada.sees(app.sent, [{{ pending: false{result} }}])"#
        );
        let report = rule_test(
            &handlers,
            r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: s.items.map(item => once(copyItem, { name: item.name })) };"#,
            &steps,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{returned}: {report}");
    }
}

/// Each way in which a handler can return a value that may be missing.
const OPTIONAL_RESULTS: [&str; 8] = [
    "note",
    "[note]",
    "({ name, note })",
    "note === undefined ? undefined : maybe",
    "note === undefined ? undefined : false",
    "s.last",
    "s.copies.find(copy => copy.name === note)",
    "s.copies.find(copy => copy.name === note)?.name",
];

fn optional_result(returned: &str) -> String {
    format!(
        r#"type Sent = {{ name: string; note?: string; maybe: string | null }};
type State = {{ copies: Default<{{ name: string }}[], []>; last?: string }};
const copy = handler<Sent, State>(({{ name, note, maybe }}, s) => {{
  s.copies.push({{ name }});
  if (note !== undefined) s.last = note;
  return {returned};
}});"#
    )
}

#[test]
fn a_handler_can_return_a_value_that_is_missing() {
    for returned in OPTIONAL_RESULTS {
        let handler = optional_result(returned);
        let source = format!(
            r#"import {{handler, pattern, type Default, type PatternState}} from "@commonfabric/pattern-language";
{handler}
export default pattern((s: PatternState<State>) => ({{ copyItem: copy(s), copies: s.copies }}));"#
        );
        let test = r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const optional = test("optional", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.copyItem, { name: "fig", maybe: null }),
    ada.sends(app.copyItem, { name: "plum", note: "plum", maybe: null }),
    ada.sends(app.copyItem, { name: "pear", note: "none", maybe: "x" }),
    ada.sees(app.copies, [{ name: "fig" }, { name: "plum" }, { name: "pear" }]),
  ];
});"#;
        let report = list_test(&source, test);
        assert_eq!(report.kind, ResultKind::Passed, "{returned}: {report}");
    }
}

#[test]
fn a_call_reads_no_result_where_the_handler_returned_none() {
    let report = rule_test(
        r#"const copy = handler<{ name: string }, State>(({ name }, s) => {
  s.copies.push({ name });
  return s.done.find(row => row.name === name)?.name;
});
const finish = handler<{ name: string }, State>(({ name }, s) => { s.done.push({ name }); });"#,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, finishItem: finish(s), copies: s.copies, sent: s.items.map(item => once<string>(copyItem, { name: item.name })) };"#,
        r#"ada.sends(app.finishItem, { name: "plum" }),
    ada.sends(app.addItem, { name: "fig" }),
    ada.sends(app.addItem, { name: "plum" }),
    ada.sees(app.copies, [{ name: "fig" }, { name: "plum" }]),
    ada.sees(app.sent, [{ pending: false }, { pending: false, result: "plum" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");

    // A handler that never returns a value.
    let report = rule_test(
        r#"const copy = handler<{ name: string }, State>(({ name }, s) => { s.copies.push({ name }); });"#,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: s.items.map(item => once<string>(copyItem, { name: item.name })) };"#,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sees(app.copies, [{ name: "fig" }]),
    ada.sees(app.sent, [{ pending: false }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_call_reads_what_a_handler_returned_from_a_branch() {
    let report = rule_test(
        r#"const copy = handler<{ name: string }, State>(({ name }, s) => {
  s.copies.push({ name });
  if (name === "fig") return;
  for (const row of s.items) { if (row.name === "plum" && name === "plum") return "a " + row.name; }
  s.done.push({ name });
  return "no " + name;
});"#,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, done: s.done, sent: s.items.map(item => once<string>(copyItem, { name: item.name })) };"#,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sends(app.addItem, { name: "plum" }),
    ada.sends(app.addItem, { name: "pear" }),
    ada.sees(app.copies, [{ name: "fig" }, { name: "plum" }, { name: "pear" }]),
    ada.sees(app.done, [{ name: "pear" }]),
    ada.sees(app.sent, [{ pending: false }, { pending: false, result: "a plum" }, { pending: false, result: "no pear" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The type that a call names can list the same cases in another order.
#[test]
fn a_call_reads_which_record_a_handler_returned() {
    let (size, name) = (
        r#"{ kind: "size"; size: number }"#,
        r#"{ kind: "name"; name: string }"#,
    );
    for [first, second] in [[size, name], [name, size]] {
        let body = format!(
            "const copyItem = copy(s);
  return {{ addItem, copyItem, sent: s.items.map(item => once<{first} | {second}>(copyItem, {{ name: item.name }})) }};"
        );
        let report = rule_test(
            r#"const copy = handler<{ name: string }, State>(({ name }, s) => {
  if (name === "fig") return { kind: "size", size: 3 } as const;
  return { kind: "name", name } as const;
});"#,
            &body,
            r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sends(app.addItem, { name: "plum" }),
    ada.sees(app.sent, [{ pending: false, result: { kind: "size", size: 3 } }, { pending: false, result: { kind: "name", name: "plum" } }])"#,
        );
        assert_eq!(report.kind, ResultKind::Passed, "{first}: {report}");
    }
}

#[test]
fn a_refused_event_reads_as_an_error_and_is_not_sent_again() {
    let handlers = r#"const copy = handler<{ name: string }, State>(({ name }, s) => {
  if (name === "fig") throw new Error("no figs");
  s.copies.push({ name });
});"#;
    let body = r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: s.items.map(item => once(copyItem, { name: item.name })) };"#;
    let report = rule_test(
        handlers,
        body,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sees(app.sent, [{ pending: false, error: "handler" }]),
    ada.sends(app.addItem, { name: "plum" }),
    ada.sees(app.copies, [{ name: "plum" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");

    // The refusal explains a later failure.
    let report = rule_test(
        handlers,
        body,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sees(app.copies, [{ name: "fig" }])"#,
    );
    let detail = &report.tests[0].failure.as_ref().unwrap().detail;
    assert!(
        detail.contains("the event of `once(copyItem)` was refused handler"),
        "{report}"
    );
}

/// The follow-up writes a field of the user scope, which shows whom it ran as.
#[test]
fn a_call_that_depends_on_a_refusal_runs_as_the_same_member() {
    let source = r#"import {handler, once, pattern, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string }[], []>; told: PerUser<Default<string, "">> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const check = handler<{ name: string }, State>(({ name }) => { if (name === "fig") throw new Error("no figs"); });
const tell = handler<{ name: string }, State>(({ name }, s) => { s.told = name; });
export default pattern((s: PatternState<State>) => {
  const checkItem = check(s);
  const tellMember = tell(s);
  return { add: add(s), checkItem, tellMember, told: s.told, sent: s.items.map(item => {
    const checked = CALL(checkItem, { name: item.name });
    const told = CALL(tellMember, checked.error !== undefined ? { name: item.name } : undefined);
    return { error: checked.error, told: told.pending };
  }) };
});"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {
  const creator = t.owner("Ada");
  const sender = t.writer("Ben");
  const app = Rules({});
  return [
    sender.sends(app.add, { name: "fig" }),
    sender.sees(app.sent, [{ error: "handler", told: false }]),
    RUNNER.sees(app.told, "fig"),
    OTHER.sees(app.told, ""),
  ];
});"#;
    for (call, runner, other) in [
        ("once", "creator", "sender"),
        ("once<PerUser<boolean>>", "sender", "creator"),
    ] {
        let tests = tests.replace("RUNNER", runner).replace("OTHER", other);
        let report = list_test(&source.replace("CALL", call), &tests);
        assert_eq!(report.kind, ResultKind::Passed, "{call}: {report}");
    }
}

/// No session signs an event that runs as the creator.
#[test]
fn a_call_that_runs_as_the_creator_has_no_session_key() {
    let source = r#"import {handler, once, pattern, type Default, type PatternState, type PerUser, type Principal} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string }[], []>; signers: Default<{ key: Principal }[], []> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const sign = handler<{ name: string }, State>((_, s, ctx) => { s.signers.push({ key: ctx.sessionKey }); });
export default pattern((s: PatternState<State>) => {
  const signItem = sign(s);
  return { add: add(s), signItem, signed: s.signers.length,
    refused: s.items.map(item => CALL(signItem, { name: item.name }).error !== undefined) };
});"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {
  const ada = t.owner("Ada");
  const app = Rules({});
  return [
    ada.sends(app.add, { name: "fig" }),
    ada.sees(app.signed, SIGNED),
    ada.sees(app.refused, [REFUSED]),
  ];
});"#;
    for (call, signed, refused) in [
        ("once", "0", "true"),
        ("once<PerUser<boolean>>", "1", "false"),
    ] {
        let tests = tests.replace("SIGNED", signed).replace("REFUSED", refused);
        let report = list_test(&source.replace("CALL", call), &tests);
        assert_eq!(report.kind, ResultKind::Passed, "{call}: {report}");
    }
}

/// The answer that the event of the instance waits for makes the agent's run due.
/// The run works for the person who added the row. That for a sender's row waits
/// for the next change of a member.
#[test]
fn an_answer_starts_an_agent_only_for_the_person_who_began() {
    let source = r#"import {agent, generateText, handler, once, pattern, type AdmitsSender, type Default, type PatternState} from "@commonfabric/pattern-language";
interface Task { text: string; topic?: string }
type State = { tasks: Default<Task[], []> };
const add = handler<AdmitsSender<{ text: string }>, State>(({ text }, s) => { s.tasks.push({ text }); });
const save = handler<{ task: Task; topic: string }, State>(({ task, topic }) => { task.topic = topic; });
export default pattern((s: PatternState<State>) => {
  const setTopic = save(s);
  return { add: add(s), setTopic, topics: s.tasks.map(task => task.topic ?? "none"),
    asked: s.tasks.map(task => {
      const topic = generateText({ prompt: task.text }).result;
      return once(setTopic, topic ? { task, topic } : undefined, task.text).pending;
    }),
    runs: s.tasks.map(task => agent<string>(task.topic ? { prompt: task.topic } : undefined).result ?? "none") };
});"#;
    let tests = r#"import {mock, test, wait} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const eve = t.sender("Eve");
  const app = Rules({});
  return [
    mock("model", { ok: "fruit" }),
    mock("harness", { ok: '"sorted"' }), mock("harness", { ok: '"sorted"' }),
    ADDS
    wait(1),
    ada.sees(app.topics, [TOPICS]),
    ada.sees(app.runs, [RUNS]),
  ];
});"#;
    for (people, topic, run) in [
        (&["ben"][..], "fruit", "sorted"),
        (&["eve"], "fruit", "none"),
        (&["eve", "ben"], "fruit", "sorted"),
    ] {
        let add = |name: &&str| format!(r#"{name}.sends(app.add, {{ text: "fig" }}),"#);
        let adds: String = people.iter().map(add).collect();
        let rows = |value: &str| vec![format!("{value:?}"); people.len()].join(", ");
        let tests = tests.replace("ADDS", &adds).replace("TOPICS", &rows(topic));
        let tests = tests.replace("RUNS", &rows(run));
        let report = list_test(source, &tests);
        assert_eq!(report.kind, ResultKind::Passed, "{people:?}: {report}");
    }
}

/// The pattern may do as its creator what the member who caused it could not.
#[test]
fn another_members_change_reaches_what_only_the_creator_may_do() {
    let source = r#"import {handler, once, pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = { staff: Principal[]; items: Default<{ name: string }[], []>; log: Confidential<Default<{ name: string }[], []>, Staff>; seen: Default<{ name: string }[], []> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const record = handler<{ name: string }, State>(({ name }, s) => {
  if (s.log.every(entry => entry.name !== name)) s.log.push({ name });
});
const show = handler<{ name: string }, State>(({ name }, s) => {
  for (const entry of s.log) s.seen.push({ name: `${name} after ${entry.name}` });
});
export default pattern((s: PatternState<State>) => {
  const recordItem = record(s);
  const showItem = show(s);
  return { add: add(s), recordItem, showItem, log: s.log, seen: s.seen,
    recorded: s.items.map(item => ({ pending: once(recordItem, { name: item.name }).pending })),
    shown: s.items.map(item => ({ pending: once(showItem, { name: item.name }).pending })) };
});"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Rules({ staff: [ada] });
  return [
    ben.sends(app.add, { name: "fig" }),
    ben.sends(app.add, { name: "plum" }),
    ada.sees(app.log, [{ name: "fig" }, { name: "plum" }]),
    ada.sees(app.shown, rows => rows.every(row => !row.pending)),
    // What only the staff may read does not reach a list that all read.
    ada.sees(app.seen, []),
  ];
});"#;
    let report = list_test(source, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Only staff may read the note, which the handler reads for every name but one.
#[test]
fn a_refusal_carries_the_label_of_what_the_handler_read() {
    let source = r#"import {handler, once, pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = { staff: Principal[]; items: Default<{ name: string }[], []>; note: Confidential<Default<string, "">, Staff>; log: Confidential<Default<string, "">, Staff> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const set = handler<{ note: string }, State>(({ note }, s) => { s.note = note; });
const check = handler<{ name: string }, State>(({ name }, s) => {
  if (name === "sold") throw new Error("sold");
  if (s.note === "closed") throw new Error("closed");
  s.log = name;
});
export default pattern((s: PatternState<State>) => {
  const checkItem = check(s);
  return { add: add(s), set: set(s), checkItem, items: s.items,
    errors: s.items.map(item => ({ error: once(checkItem, { name: item.name }).error })) };
});"#;
    let run = |note: &str, name: &str, last: &str| {
        let tests = format!(
            r#"import {{test}} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {{
  const owner = t.owner("Ada");
  const sam = t.writer("Sam");
  const lin = t.reader("Lin");
  const app = Rules({{ staff: [owner, sam] }});
  return [
    sam.sends(app.set, {{ note: "{note}" }}),
    sam.sends(app.add, {{ name: "{name}" }}),
    lin.sees(app.items, [{{ name: "{name}" }}]),
    {last},
  ];
}});"#
        );
        list_test(source, &tests)
    };
    let withheld = [("closed", r#""handler""#), ("open", "undefined")].map(|(note, error)| {
        let seen = format!("sam.sees(app.errors, [{{ error: {error} }}])");
        let report = run(note, "fig", &seen);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
        let seen = r#"lin.sees(app.errors, [{ error: "handler" }])"#;
        let report = run(note, "sold", seen);
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
        let report = run(
            note,
            "fig",
            "lin.sees(app.errors, rows => rows.length === 1)",
        );
        let failure = report.tests[0].failure.as_ref().expect("a withheld error");
        // The runner adds a line for the author when it refused an event.
        failure.detail.lines().next().map(str::to_owned)
    });
    // Lin gets the list without the error, and does not learn whether the call
    // was refused (VIEW-79).
    assert_eq!(
        withheld,
        [(); 2].map(|()| Some("a value is unavailable (error)".into()))
    );
}

/// The server refuses it as well, because a rule's event has no creator.
#[test]
fn a_rules_event_cannot_create_an_instance() {
    let source = r#"import {handler, once, pattern, UI, type Default, type InstanceRef, type JSX, type PatternState} from "@commonfabric/pattern-language";
interface Card { title: string }
export const Note = pattern((s: PatternState<{ title: string }>): { title: string; [UI]: JSX.Element } => ({ title: s.title, [UI]: <p>{s.title}</p> }));
type State = { names: Default<{ name: string }[], []>; cards: Default<{ item: InstanceRef<Card> }[], []> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.names.push({ name }); });
const make = handler<{ title: string }, State>(({ title }, s) => {
  const item: InstanceRef<Card> = Note({ title });
  s.cards.push({ item });
});
export default pattern((s: PatternState<State>) => {
  const makeCard = make(s);
  return { add: add(s), makeCard, titles: s.cards.map(card => card.item.title),
    sent: s.names.map(row => ({ error: once(makeCard, { title: row.name }).error })) };
});"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {
  const ada = t.owner("Ada");
  const app = Rules({});
  return [
    ada.sends(app.makeCard, { title: "One" }),
    ada.sends(app.add, { name: "Two" }),
    ada.sees(app.sent, [{ error: "unsupported" }]),
    ada.sees(app.titles, ["One"]),
  ];
});"#;
    let report = list_test(source, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The order of the calls decides which rule runs first. An event that a held
/// event causes is sent in both orders.
#[test]
fn events_over_the_allowance_wait_for_the_next_second() {
    let names = serde_json::to_string(&(0..65).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let names = names.unwrap();
    let copied = "copied: s.items.map(item => once(copyItem, { name: item.name }))";
    let finished = "finished: s.copies.map(item => once(finishItem, { name: item.name }))";
    for (first, second) in [(copied, finished), (finished, copied)] {
        let report = rule_test(
            COPY,
            &format!(
                r#"const copyItem = copy(s);
  const finishItem = finish(s);
  return {{
    addItem, copyItem, finishItem, addMany: addMany(s), copies: s.copies, done: s.done,
    {first},
    {second},
  }};"#
            ),
            &format!(
                r#"ada.sends(app.addMany, {{ names: {names} }}),
    ada.sees(app.copies, rows => rows.length === 64),
    ada.sees(app.copied, rows => rows.filter(row => row.pending).length === 1),
    wait(999),
    ada.sees(app.copies, rows => rows.length === 64),
    wait(1),
    ada.sees(app.copies, rows => rows.length === 65),
    ada.sees(app.done, rows => rows.length === 65)"#
            ),
        );
        assert_eq!(report.kind, ResultKind::Passed, "{first} first: {report}");
    }
}

/// Ada's call for the last of the 65 items waits for the next second.
const READ_AT_THE_ALLOWANCE: &str = r#"const finishItem = finish(s);
  return { addItem, addMany: addMany(s), finishItem, done: s.done,
    sent: s.items.map(item => once<PerUser<boolean>>(finishItem, { name: item.name })) };"#;

fn read_at_the_allowance(actors: &str, then: &str) {
    let names = serde_json::to_string(&(0..65).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let steps = format!(
        r#"ben.sends(app.addMany, {{ names: {} }}),
    wait(5000),
    ben.sees(app.done, rows => rows.length === 65),
    ada.sees(app.sent, rows => rows.length === 65),
    ben.sees(app.done, rows => rows.length === 129),
    ben.sends(app.addMany, {{ names: ["plum"] }}),
    {then}
    ben.sees(app.done, rows => rows.length === 130),
    wait(1000),
    ben.sees(app.done, rows => rows.length === 132)"#,
        names.unwrap()
    );
    let report = rule_test_with(actors, COPY, READ_AT_THE_ALLOWANCE, &steps);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A read sends every event of the calls that it reads, also when it is
/// repeated for the ones that it left held.
#[test]
fn a_read_that_is_repeated_sends_the_events_that_appeared_since() {
    read_at_the_allowance("", "");
}

/// Both sessions leave an event held, and the first repeated read sends both.
#[test]
fn a_repeated_read_sends_the_events_that_another_session_left_held() {
    read_at_the_allowance(
        r#"const phone = ada.session("phone");"#,
        "phone.sees(app.sent, rows => rows.length === 66),",
    );
}

/// Three chains send more events than the allowance of a second, so some of
/// their events are held on the way to the limit. Two chains use all of it.
#[test]
fn a_rule_that_causes_itself_stops_at_the_hop_limit() {
    let handlers = r#"const repeat = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const tell = handler<{ name: string }, State>(({ name }, s) => { s.done.push({ name }); });
const addMany = handler<{ names: string[] }, State>(({ names }, s) => {
  for (const name of names) s.items.push({ name });
});"#;
    let body = r#"const repeatItem = repeat(s);
  const tellItem = tell(s);
  return { addMany: addMany(s), repeatItem, tellItem, items: s.items, done: s.done, sent: s.items.map(item => {
    const sent = once(repeatItem, { name: item.name });
    const told = once(tellItem, sent.error !== undefined ? { name: item.name } : undefined);
    return { error: sent.error, told: told.error };
  }) };"#;
    for (chains, names, at_once) in [
        (1, r#"["fig"]"#, 33),
        (2, r#"["fig", "plum"]"#, 66),
        (3, r#"["fig", "plum", "pear"]"#, 67),
    ] {
        let rows = 33 * chains;
        let report = rule_test(
            handlers,
            body,
            &format!(
                r#"ada.sends(app.addMany, {{ names: {names} }}),
    ada.sees(app.items, rows => rows.length === {at_once}),
    wait(5000),
    ada.sees(app.items, rows => rows.length === {rows}),
    ada.sees(app.sent, rows => rows.filter(row => row.error === "budget").length === {chains}),
    ada.sees(app.sent, rows => rows.every(row => row.error === row.told)),
    ada.sees(app.done, [])"#
            ),
        );
        assert_eq!(report.kind, ResultKind::Passed, "{names}: {report}");
    }
}

/// The events of both chains that are over the limit wait for the next second.
/// Ada has a call of their own for the row that Ben adds before that.
#[test]
fn a_call_outside_a_chain_does_not_count_toward_its_hop_limit() {
    let report = rule_test(
        COPY,
        r#"const copyItem = copy(s);
  const finishItem = finish(s);
  return {
    addItem, copyItem, finishItem, addMany: addMany(s), done: s.done,
    sent: s.items.map(item => ({ error: once(addItem, item.name === "fig" ? { name: item.name } : undefined).error })),
    told: s.items.map(item => ({ error: once<PerUser<boolean>>(finishItem, item.name === "note" ? { name: item.name } : undefined).error })),
  };"#,
        r#"ada.sends(app.addMany, { names: ["fig", "fig"] }),
    ben.sends(app.addItem, { name: "note" }),
    ada.sees(app.sent, rows => rows.every(row => row.error === undefined)),
    wait(1000),
    ada.sees(app.sent, rows => rows.filter(row => row.error === "budget").length === 2),
    ada.sees(app.told, rows => rows.every(row => row.error === undefined)),
    ada.sees(app.done, [{ name: "note" }, { name: "note" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_user_scope_event_is_sent_on_that_users_first_read() {
    let report = rule_test(
        COPY,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: once<PerUser<boolean>>(copyItem, s.items.length > 0 ? { name: "seen" } : undefined) };"#,
        r#"ada.sends(app.addItem, { name: "fig" }),
    ada.sees(app.copies, [{ name: "seen" }]),
    ben.sees(app.copies, [{ name: "seen" }]),
    ben.sees(app.sent, sent => !sent.pending),
    ben.sees(app.copies, [{ name: "seen" }, { name: "seen" }]),
    ben.sees(app.sent, sent => !sent.pending),
    ben.sees(app.copies, [{ name: "seen" }, { name: "seen" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A refusal would be recorded, and the reader could write later.
#[test]
fn a_reader_sends_no_user_scope_event() {
    let report = rule_test_with(
        r#"const lin = t.reader("Lin");"#,
        COPY,
        r#"const copyItem = copy(s);
  return { addItem, copyItem, copies: s.copies, sent: once<PerUser<boolean>>(copyItem, s.items.length > 0 ? { name: "seen" } : undefined) };"#,
        r#"ada.sends(app.addItem, { name: "fig" }),
    lin.sees(app.sent, sent => sent.pending && sent.error === undefined),
    lin.sees(app.sent, sent => sent.pending && sent.error === undefined),
    lin.sees(app.copies, [{ name: "seen" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The page itself does not read the calls. Only its list does.
#[test]
fn a_page_sends_the_user_scope_events_of_its_lists() {
    let source = r#"import {handler, once, pattern, UI, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string }[], []>; seen: Default<{ name: string }[], []> };
const add = handler<{ name: string }, State>(({ name }, s) => { s.items.push({ name }); });
const see = handler<{ name: string }, State>(({ name }, s) => { s.seen.push({ name }); });
export default pattern((s: PatternState<State>) => {
  const seeItem = see(s);
  return { add: add(s), seeItem, seen: s.seen, [UI]: <div role="group" aria-label="Items">
    {s.items.map(item => <p>{once<PerUser<boolean>>(seeItem, { name: item.name }).pending ? "new" : item.name}</p>)}
  </div> };
});"#;
    let tests = r#"import {control, test} from "@commonfabric/pattern-language/test";
import Items from "./main.tsx";
export const items = test("items", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const lin = t.reader("Lin");
  const app = Items({});
  return [
    ada.sends(app.add, { name: "fig" }),
    ada.sees(app.seen, [{ name: "fig" }]),
    lin.sees(control("group", "Items").textContent, "new"),
    ada.sees(app.seen, [{ name: "fig" }]),
    ben.sees(control("group", "Items").textContent, "fig"),
    ada.sees(app.seen, [{ name: "fig" }, { name: "fig" }]),
  ];
});"#;
    let report = list_test(source, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn an_agent_run_waits_for_its_reply_and_reads_a_failure_as_an_error() {
    let body =
        r#"return { addItem, runs: s.items.map(item => agent<string>({ prompt: item.name })) };"#;
    for (reply, error, class) in [
        (r#"{ error: "Timeout" }"#, "Agent request failed", "gateway"),
        (r#"{ error: "Closed" }"#, "Agent request failed", "gateway"),
        (
            r#"{ error: "Connector" }"#,
            "Agent request failed",
            "gateway",
        ),
        (r#"{ ok: "" }"#, "Agent request failed", "other"),
        (r#"{ ok: "7" }"#, "Agent request failed", "other"),
        (r#"{ ok: "No agent ran." }"#, "No agent ran.", "other"),
        (
            r#"{ ok: "!limit\nRequest limit." }"#,
            r#"!limit\nRequest limit."#,
            "other",
        ),
        (
            r#"{ ok: "!unknown\nReason." }"#,
            r#"!unknown\nReason."#,
            "other",
        ),
    ] {
        let report = rule_test(
            "",
            body,
            &format!(
                r#"ada.sends(app.addItem, {{ name: "fig" }}),
    wait({{ hours: 1 }}),
    ada.sees(app.runs, [{{ pending: true, error: undefined }}]),
    mock("harness", {reply}),
    ada.sees(app.runs, [{{ pending: true, error: undefined }}]),
    wait(1),
    ada.sees(app.runs, [{{ pending: false, error: "{error}", stopClass: "{class}" }}])"#
            ),
        );
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }

    let report = rule_test(
        "",
        body,
        r#"ada.sends(app.addItem, { name: "fig" }),
    wait(1),
    ada.sees(app.runs, [{ pending: false }])"#,
    );
    let detail = &report.tests[0].failure.as_ref().unwrap().detail;
    assert!(
        detail.contains("`agent` call waits for a reply"),
        "{report}"
    );
}

#[test]
fn replies_go_to_the_runs_of_a_list_in_row_order() {
    let report = rule_test(
        COPY,
        r#"return { addItem, addMany: addMany(s), runs: s.items.map(item => agent<string>({ prompt: item.name })) };"#,
        r#"ada.sends(app.addMany, { names: ["a", "b", "c", "d", "e"] }),
    mock("harness", { ok: '"1"' }), mock("harness", { ok: '"2"' }), mock("harness", { ok: '"3"' }),
    mock("harness", { ok: '"4"' }), mock("harness", { ok: '"5"' }),
    wait(1),
    ada.sees(app.runs, [{ result: "1" }, { result: "2" }, { result: "3" }, { result: "4" }, { result: "5" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

const REVIEW_TOPICS: &str = r#"import {generateText, handler, once, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
interface Review { text: string; topic?: string }
type State = { reviews: Default<Review[], []> };
const addReviews = handler<{ texts: string[] }, State>(({ texts }, s) => {
  for (const text of texts) s.reviews.push({ text });
});
const editReview = handler<{ from: string; to: string }, State>(({ from, to }, s) => {
  const review = s.reviews.find(r => r.text === from);
  if (review) review.text = to;
});
const removeReview = handler<{ text: string }, State>(({ text }, s) => {
  const review = s.reviews.find(r => r.text === text);
  if (review) s.reviews.remove(review);
});
const setTopic = handler<{ review: Review; topic: string }, State>(({ review, topic }) => {
  review.topic = topic;
});
export default pattern((s: PatternState<State>) => {
  const save = setTopic(s);
  return {
    add: addReviews(s), edit: editReview(s), remove: removeReview(s), save, reviews: s.reviews,
    waiting: s.reviews.map((review) => {
      const answer = generateText({ system: "Name the topic.", prompt: review.text });
      const topic = answer.error ? `error ${answer.error}` : answer.result;
      return once(save, topic ? { review, topic } : undefined, review.text).pending;
    }),
  };
});"#;

fn topics_test(steps: &str) -> Report {
    reviews_test(REVIEW_TOPICS, steps)
}

fn reviews_test(source: &str, steps: &str) -> Report {
    let tests = format!(
        r#"import {{mock, test, wait}} from "@commonfabric/pattern-language/test";
import Reviews from "./main.tsx";
export const topics = test("topics", t => {{
  const ada = t.owner("Ada");
  const app = Reviews({{}});
  return [{steps}];
}});"#
    );
    list_test(source, &tests)
}

#[test]
fn a_rule_stores_the_reply_to_each_row_in_row_order() {
    let report = topics_test(
        r#"mock("model", { ok: "price" }), mock("model", { error: "Timeout" }), mock("model", { ok: "taste" }),
    ada.sends(app.add, { texts: ["cheap", "slow", "sweet"] }),
    wait(1),
    ada.sees(app.reviews, [{ topic: "price" }, { topic: "error Timeout" }, { topic: "taste" }]),
    ada.sees(app.waiting, [false, false, false]),
    mock("model", { ok: "size" }),
    ada.sends(app.edit, { from: "sweet", to: "large" }),
    wait(1),
    ada.sees(app.reviews, [{ topic: "price" }, { topic: "error Timeout" }, { topic: "size" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The reply that waits is for the row that is left, so the request of the
/// removed row was canceled before it was sent.
#[test]
fn removing_a_row_cancels_its_request() {
    let report = topics_test(
        r#"ada.sends(app.add, { texts: ["cheap", "sweet"] }),
    ada.sends(app.remove, { text: "cheap" }),
    mock("model", { ok: "taste" }),
    wait(1),
    ada.sees(app.reviews, [{ text: "sweet", topic: "taste" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Removing a review as a reader releases its demand without replacing the
/// writer who requested the other review.
#[test]
fn a_reader_can_release_a_rules_demand() {
    let source = REVIEW_TOPICS
        .replace("type Default,", "type AdmitsSender, type Default,")
        .replace(
            "handler<{ text: string },",
            "handler<AdmitsSender<{ text: string }>,",
        );
    let report = list_test(
        &source,
        r#"import {mock, test, wait} from "@commonfabric/pattern-language/test";
import Reviews from "./main.tsx";
export const topics = test("topics", t => {
  const ada = t.owner("Ada");
  const lin = t.reader("Lin");
  const app = Reviews({});
  return [
    ada.sends(app.add, { texts: ["cheap", "sweet"] }),
    lin.sends(app.remove, { text: "cheap" }),
    mock("model", { ok: "taste" }),
    wait(1),
    ada.sees(app.reviews, [{ text: "sweet", topic: "taste" }]),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Both requests of a row get their replies before the ones of the next row.
#[test]
fn two_requests_of_each_row_get_their_replies_in_row_order() {
    let report = list_test(
        r#"import {generateText, handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
interface Review { text: string }
type State = { reviews: Default<Review[], []> };
const addReviews = handler<{ texts: string[] }, State>(({ texts }, s) => {
  for (const text of texts) s.reviews.push({ text });
});
export default pattern((s: PatternState<State>) => ({
  add: addReviews(s),
  found: s.reviews.map((review) => ({
    topic: generateText({ system: "Name the topic.", prompt: review.text }).result,
    mood: generateText({ system: "Name the mood.", prompt: review.text }).result,
  })),
}));"#,
        r#"import {mock, test, wait} from "@commonfabric/pattern-language/test";
import Reviews from "./main.tsx";
export const topics = test("topics", t => {
  const ada = t.owner("Ada");
  const app = Reviews({});
  return [
    ada.sends(app.add, { texts: ["cheap", "sweet"] }),
    ada.sees(app.found, [{}, {}]),
    mock("model", { ok: "price" }), mock("model", { ok: "glad" }),
    mock("model", { ok: "taste" }), mock("model", { ok: "calm" }),
    wait(1),
    ada.sees(app.found, [{ topic: "price", mood: "glad" }, { topic: "taste", mood: "calm" }]),
  ];
});"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Two rows with one prompt share the reply that the first of them is given.
#[test]
fn rows_with_equal_prompts_share_the_reply_of_the_first() {
    let asks = REVIEW_TOPICS.find("      const topic = ").unwrap();
    let end = asks + REVIEW_TOPICS[asks..].find("    }),").unwrap();
    let (head, tail) = (&REVIEW_TOPICS[..asks], &REVIEW_TOPICS[end..]);
    let viewed = format!("{head}      return {{ topic: answer.result }};\n{tail}");
    let topics = ["1", "2", "3", "2", "1"].map(|topic| format!("{{ topic: \"{topic}\" }}"));
    for (source, list) in [(REVIEW_TOPICS, "reviews"), (&viewed, "waiting")] {
        let report = reviews_test(
            source,
            &format!(
                r#"mock("model", {{ ok: "1" }}), mock("model", {{ ok: "2" }}), mock("model", {{ ok: "3" }}),
    ada.sends(app.add, {{ texts: ["a", "b", "c", "b", "a"] }}),
    ada.sees(app.waiting, rows => rows.length === 5),
    wait(1),
    ada.sees(app.{list}, [{}])"#,
                topics.join(", ")
            ),
        );
        assert_eq!(report.kind, ResultKind::Passed, "{report}");
    }
}

#[test]
fn a_rule_stores_the_error_of_a_call_that_may_send_no_request() {
    let source =
        REVIEW_TOPICS.replace("prompt: review.text", "prompt: review.text, maxRequests: 0");
    let report = reviews_test(
        &source,
        r#"ada.sends(app.add, { texts: ["cheap"] }),
    wait(1),
    ada.sees(app.reviews, [{ topic: "error Budget" }]),
    ada.sees(app.waiting, [false])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// One interval admits 64 requests. The others are sent in the next one, also
/// without another step.
#[test]
fn a_rule_sends_the_requests_over_the_rate_in_the_next_interval() {
    let list = |entry: fn(usize) -> String| Vec::from_iter((0..70).map(entry)).join(", ");
    let texts = list(|n| format!(r#""review {n}""#));
    let mocks = list(|n| format!(r#"mock("model", {{ ok: "topic {n}" }})"#));
    let topics = list(|n| format!(r#"{{ topic: "topic {n}" }}"#));
    let report = topics_test(&format!(
        r#"{mocks},
    ada.sends(app.add, {{ texts: [{texts}] }}),
    wait(1),
    ada.sees(app.reviews, rows => rows.filter(row => row.topic !== undefined).length === 64),
    ada.sees(app.waiting, rows => rows.filter(pending => pending).length === 6),
    wait(1000),
    ada.sees(app.waiting, rows => rows.every(pending => !pending)),
    ada.sees(app.reviews, [{topics}])"#
    ));
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A run is a request of the member whose step caused it, and each member may
/// ask the harness.
#[test]
fn every_member_can_start_an_agent_run() {
    let report = rule_test(
        "",
        r#"return { addItem, runs: s.items.map(item => agent<string>({ prompt: item.name })) };"#,
        r#"mock("harness", { ok: '"sweet"' }),
    ben.sends(app.addItem, { name: "plum" }),
    ada.sees(app.runs, [{ pending: true, error: undefined }]),
    wait(1),
    ada.sees(app.runs, [{ pending: false, result: "sweet" }]),
    ben.sees(app.runs, [{ pending: false, result: "sweet" }])"#,
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// An answered run no longer explains a later failure.
#[test]
fn a_report_names_a_waiting_agent_run_only_while_it_waits() {
    for (replies, waits) in [
        ("", true),
        (r#"mock("harness", { ok: '"sweet"' }), "#, false),
    ] {
        let report = rule_test(
            "",
            r#"return { addItem, runs: s.items.map(item => agent<string>({ prompt: item.name })) };"#,
            &format!(
                r#"ada.sends(app.addItem, {{ name: "fig" }}),
    {replies}wait(1),
    ada.sees(app.runs, [])"#
            ),
        );
        let detail = &report.tests[0].failure.as_ref().unwrap().detail;
        let named = detail.contains("`agent` call waits for a reply");
        assert_eq!(named, waits, "{report}");
    }
}

/// `told` is a field of the user scope, which shows whom each event ran as.
#[test]
fn a_held_event_runs_as_the_creator_whoever_caused_it() {
    let source = r#"import {handler, once, pattern, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string }[], []>; told: PerUser<Default<string, "">> };
const add = handler<{ names: string[] }, State>(({ names }, s) => { for (const name of names) s.items.push({ name }); });
const tell = handler<{ name: string }, State>(({ name }, s) => { s.told = name; });
export default pattern((s: PatternState<State>) => {
  const tellMember = tell(s);
  return { add: add(s), tellMember, told: s.told, sent: s.items.map(item => once(tellMember, { name: item.name })) };
});"#;
    let names = serde_json::to_string(&(0..65).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let names = names.unwrap();
    let tests = format!(
        r#"import {{test, wait}} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {{
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Rules({{}});
  return [
    ada.sends(app.add, {{ names: {names} }}),
    ben.sends(app.add, {{ names: ["plum"] }}),
    ada.sees(app.sent, rows => rows.filter(row => row.pending).length === 2),
    ben.sees(app.told, ""),
    wait(1000),
    ada.sees(app.sent, rows => rows.every(row => !row.pending)),
    ben.sees(app.told, ""),
    ada.sees(app.told, told => told === "item 64" || told === "plum"),
  ];
}});"#
    );
    let report = list_test(source, &tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A sender's change starts the calls that run as the creator, at once or when
/// an allowance renews. The run of an agent waits for the next change of a member.
#[test]
fn a_senders_change_starts_the_calls_of_the_creator() {
    let source = r#"import {agent, handler, once, pattern, type AdmitsSender, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { items: Default<{ name: string }[], []>; copies: Default<{ name: string }[], []> };
const add = handler<{ names: string[] }, State>(({ names }, s) => { for (const name of names) s.items.push({ name }); });
const offer = handler<AdmitsSender<{ name: string }>, State>(({ name }, s) => { s.items.push({ name }); });
const copy = handler<{ name: string }, State>(({ name }, s) => { s.copies.push({ name }); });
export default pattern((s: PatternState<State>) => {
  const copyItem = copy(s);
  return { add: add(s), offer: offer(s), copyItem, copies: s.copies,
    sent: s.items.map(item => once(copyItem, { name: item.name })),
    runs: s.copies.map(row => {
      const run = agent<string>(row.name === "plum" ? { prompt: row.name } : undefined);
      return { result: run.result, error: run.error };
    }) };
});"#;
    let names = serde_json::to_string(&(0..64).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let names = names.unwrap();
    let tests = format!(
        r#"import {{mock, test, wait}} from "@commonfabric/pattern-language/test";
import Rules from "./main.tsx";
export const rules = test("rules", t => {{
  const ada = t.owner("Ada");
  const eve = t.sender("Eve");
  const app = Rules({{}});
  return [
    mock("harness", {{ ok: '"done"' }}),
    eve.sends(app.offer, {{ name: "kiwi" }}),
    ada.sees(app.copies, [{{ name: "kiwi" }}]),
    wait(1000),
    ada.sends(app.add, {{ names: {names} }}),
    eve.sends(app.offer, {{ name: "plum" }}),
    ada.sees(app.copies, rows => rows.length === 65),
    wait(1000),
    ada.sees(app.copies, rows => rows.length === 66 && rows.some(row => row.name === "plum")),
    ada.sees(app.runs, rows => rows.every(row => row.result === undefined && row.error === undefined)),
    ada.sends(app.add, {{ names: ["fig"] }}),
    wait(1000),
    ada.sees(app.copies, rows => rows.length === 67),
    ada.sees(app.runs, rows => rows.some(row => row.result === "done")),
  ];
}});"#
    );
    let report = list_test(source, &tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// Ben reads `copied` and never `finished`, whose calls stay unsent for them.
#[test]
fn a_wait_sends_only_the_held_events_of_a_view_that_was_read() {
    let names = serde_json::to_string(&(0..65).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let names = names.unwrap();
    let report = rule_test(
        COPY,
        r#"const copyItem = copy(s);
  const finishItem = finish(s);
  return {
    addItem, copyItem, finishItem, addMany: addMany(s), copies: s.copies, done: s.done,
    copied: s.items.map(item => once<PerUser<boolean>>(copyItem, { name: item.name })),
    finished: s.items.map(item => once<PerUser<boolean>>(finishItem, { name: item.name })),
  };"#,
        &format!(
            r#"ada.sends(app.addMany, {{ names: {names} }}),
    ben.sees(app.copied, rows => rows.length === 65),
    ada.sees(app.copies, rows => rows.length === 128),
    ada.sees(app.done, rows => rows.length === 64),
    wait(1000),
    ada.sees(app.copies, rows => rows.length === 130),
    ada.sees(app.done, rows => rows.length === 65)"#
        ),
    );
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The value of a call is private to the creator, whose field its handler read.
/// The calls that another member causes run all the same.
#[test]
fn a_private_result_does_not_stop_the_calls_that_another_member_causes() {
    let source = r#"import {handler, once, pattern, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = {
  items: Default<{ name: string; ready: boolean }[], []>;
  copies: PerUser<Confidential<Default<{ name: string }[], []>, Own>>;
  mine: PerUser<Confidential<Default<string, "x">, Own>>;
};
const add = handler<{ name: string; ready: boolean }, State>(({ name, ready }, s) => { s.items.push({ name, ready }); });
const addMany = handler<{ names: string[] }, State>(({ names }, s) => {
  for (const name of names) s.items.push({ name, ready: true });
});
const finish = handler<{ name: string }, State>(({ name }, s) => {
  for (const item of s.items) if (item.name === name) item.ready = true;
});
const copy = handler<{ name: string }, State>(({ name }, s) => {
  if (s.mine === "") throw new Error("unset");
  s.copies.push({ name });
});
export default pattern((s: PatternState<State>) => {
  const copyItem = copy(s);
  return {
    add: add(s), addMany: addMany(s), finish: finish(s), copyItem, copies: s.copies,
    sent: s.items.filter(item => item.ready).map(item => once(copyItem, { name: item.name })),
  };
});"#;
    let names = serde_json::to_string(&(0..65).map(|i| format!("item {i}")).collect::<Vec<_>>());
    let tests = r#"import {test, wait} from "@commonfabric/pattern-language/test";
import Shared from "./main.tsx";
export const shared = test("shared", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Shared({});
  return [
    ada.sends(app.add, { name: "fig", ready: true }),
    ada.sees(app.copies, [{ name: "fig" }]),
    ada.sees(app.sent, [{ pending: false }]),
    ben.sends(app.add, { name: "plum", ready: true }),
    ada.sees(app.copies, [{ name: "fig" }, { name: "plum" }]),
    ada.sends(app.add, { name: "pear", ready: false }),
    ben.sends(app.finish, { name: "pear" }),
    ada.sees(app.copies, [{ name: "fig" }, { name: "plum" }, { name: "pear" }]),
    ben.sends(app.addMany, { names: NAMES }),
    // The three calls before these used the same interval.
    ada.sees(app.copies, rows => rows.length === 64),
    wait(1000),
    ada.sees(app.copies, rows => rows.length === 68),
    ben.sees(app.copies, []),
  ];
});"#;
    let report = list_test(source, &tests.replace("NAMES", &names.unwrap()));
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_rule_that_faults_fails_the_step_that_caused_it() {
    let send = r#"ada.sends(app.addItem, { name: "fig" })"#;
    let body = |event: &str| {
        format!(
            "const copyItem = copy(s);
  return {{ addItem, copyItem, sent: s.items.map(item => once(copyItem, {{ name: {event} }})) }};"
        )
    };
    let handler = COPY.replacen(
        "s.copies.push({ name })",
        "s.copies.push({ name: name.repeat(-1) })",
        1,
    );
    for (handlers, body, expected) in [
        (
            handler.as_str(),
            body("item.name"),
            "the event of `once(copyItem)`: fault: Range",
        ),
        (
            COPY,
            body("item.name.repeat(-1)"),
            "`once(copyItem)` could not run for a row of its list because",
        ),
    ] {
        let report = rule_test(handlers, &body, send);
        let failure = report.tests[0].failure.as_ref().expect("a failed step");
        assert_eq!(failure.step, send, "{report}");
        assert!(failure.detail.contains(expected), "{report}");
    }
}

const TASKS: &str = r#"import {handler, pattern, type Default, type PatternState, UI} from "@commonfabric/pattern-language";
type Task = { title: string; size: number; done: boolean };
type State = { tasks: Default<Task[], []>; note: Default<string, ""> };
const add = handler<{ title: string; size: number }, State>(({ title, size }, s) => {
  s.tasks.push({ title, size, done: false });
});
// Finishes tasks in order until the next one does not fit.
const work = handler<{ hours: number }, State>(({ hours }, s) => {
  let left = hours;
  for (const task of s.tasks) {
    if (task.done) continue;
    if (task.size > left) break;
    task.done = true;
    left -= task.size;
  }
  s.note = `${left} left`;
});
const count = handler<{ step: number }, State>(({ step }, s) => {
  s.note = "started";
  let n = 0;
  while (n < 10) n += step;
  s.note = `${n}`;
});
function bar(size: number): string {
  let text = "";
  for (let i = 0; ; i++) {
    if (i === size) break;
    if (i % 2 === 1) continue;
    text += "=";
  }
  do { text += "|"; } while (text.length < 3);
  return text;
}
export default pattern((s: PatternState<State>) => ({
  add: add(s), work: work(s), count: count(s), note: s.note,
  done: s.tasks.filter(task => task.done).map(task => ({ title: task.title })),
  [UI]: <ul role="group" aria-label="Sizes">{s.tasks.map(task => <li>{bar(task.size)}</li>)}</ul>,
}));"#;

#[test]
fn a_handler_and_a_view_repeat_and_leave_loops() {
    let tests = r#"import {control, test} from "@commonfabric/pattern-language/test";
import Tasks from "./main.tsx";
export const loops = test("loops", t => {
  const ada = t.owner("Ada");
  const app = Tasks({});
  return [
    ada.sends(app.add, { title: "fig", size: 2 }),
    ada.sends(app.add, { title: "plum", size: 5 }),
    ada.sends(app.add, { title: "pear", size: 1 }),
    ada.sees(control("group", "Sizes").textContent, "=||===|=||"),
    ada.sends(app.work, { hours: 4 }),
    ada.sees(app.done, [{ title: "fig" }]),
    ada.sees(app.note, "2 left"),
    ada.sends(app.work, { hours: 9 }),
    ada.sees(app.done, [{ title: "fig" }, { title: "plum" }, { title: "pear" }]),
    ada.sees(app.note, "3 left"),
    ada.sends(app.count, { step: 4 }),
    ada.sees(app.note, "12"),
  ];
});"#;
    let report = list_test(TASKS, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

fn board_report(app: &str, board: &str, test: &str) -> Report {
    let plan = compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: [
            ("main.test.ts".into(), test.into()),
            ("board.ts".into(), board.into()),
            ("app.ts".into(), app.into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap();
    run_test_plan(&plan, 4786, None)
}

#[test]
fn loops_visit_the_rows_of_a_live_instance() {
    let app = r#"import {pattern, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Item = { title: string; size: number };
type State = { board: InstanceRef<{ items: Item[] }> };
function upTo(items: readonly Item[], limit: number): string {
  let titles = "";
  for (const item of items) {
    if (item.size === 0) continue;
    if (item.size > limit) break;
    titles += item.title;
  }
  return titles;
}
function longest(items: readonly Item[]): number {
  let best = 0;
  let i = 0;
  while (i < items.length) {
    best = Math.max(best, items.at(i)?.size ?? 0);
    i++;
  }
  return best;
}
export const App = pattern((s: PatternState<State>) => ({
  all: upTo(s.board.items, 9), some: upTo(s.board.items, 3), two: upTo(s.board.items.slice(0, 2), 9),
  match: upTo(s.board.items.filter(item => item.title === "c").slice(0, 1), 9),
  longest: longest(s.board.items),
}));"#;
    let board = r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type Item = { title: string; size: number };
type State = { rows: Default<Item[], []> };
const add = handler<Item, State>((item, s) => { s.rows.push(item); });
export const Board = pattern((s: PatternState<State>) => ({
  add: add(s), items: s.rows.map(row => ({ title: row.title, size: row.size })),
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import {App} from "./app.ts";
import {Board} from "./board.ts";
export const rows = test("rows of a live instance", t => {
  const ada = t.owner("Ada");
  const board = Board({});
  const app = App({ board });
  return [
    ada.sees(app.all, ""), ada.sees(app.longest, 0),
    ada.sends(board.add, { title: "a", size: 2 }),
    ada.sends(board.add, { title: "b", size: 0 }),
    ada.sends(board.add, { title: "c", size: 5 }),
    ada.sends(board.add, { title: "d", size: 1 }),
    ada.sees(app.all, "acd"), ada.sees(app.some, "a"), ada.sees(app.two, "a"),
    ada.sees(app.match, "c"), ada.sees(app.longest, 5),
  ];
});"#;
    let report = board_report(app, board, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// The contract that the reader declares names no readers, so the compiler
/// cannot refuse these outputs.
#[test]
fn an_output_that_a_loop_over_a_live_instance_decides_keeps_its_readers() {
    let roles = r#"type Staff = readonly [UserRole<"staff">]; type Guests = readonly [UserRole<"guests">];"#;
    let app = r#"import {pattern, type Confidential, type Default, type InstanceRef, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
ROLES
type Item = { size: number };
type State = { staff: Principal[]; guests: Principal[]; board: InstanceRef<{ items: Item[] }>; visible: Confidential<Default<number, 3>, Guests> };
type Out = { total: number; open: Confidential<number, Guests>; arm: Confidential<number, Guests>; window: Confidential<number, Guests> };
function passes(items: readonly Item[]): number {
  for (const item of items) { if (item.size > 1) break; }
  return 1;
}
export const App = pattern<State, Out>((s: PatternState<State>) => {
  const total = passes(s.board.items);
  return {
    total, open: s.visible,
    arm: s.visible > 1 ? passes(s.board.items) : 0,
    window: s.visible > 1 ? passes(s.board.items.slice(0, 2)) : 0,
  };
});"#
        .replace("ROLES", roles);
    let board = r#"import {pattern, type Confidential, type Default, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
ROLES
type State = { staff: Principal[]; guests: Principal[]; rows: Confidential<Default<{ size: number }[], []>, Staff> };
export const Board = pattern((s: PatternState<State>) => ({
  items: s.rows.map(row => ({ size: row.size })),
}));"#
        .replace("ROLES", roles);
    for (output, seen) in [("open", 3), ("arm", 1), ("window", 1)] {
        for readers in ["Staff", "Guests"] {
            let board = board.replace("[]>, Staff>", &format!("[]>, {readers}>"));
            let tests = format!(
                r#"import {{test}} from "@commonfabric/pattern-language/test";
import {{App}} from "./app.ts";
import {{Board}} from "./board.ts";
export const labels = test("labels", t => {{
  const ada = t.owner("Ada"); const sam = t.writer("Sam"); const lin = t.reader("Lin");
  const board = Board({{ staff: [sam], guests: [lin] }});
  const app = App({{ staff: [sam], guests: [lin], board }});
  return [lin.sees(app.{output}, {seen})];
}});"#
            );
            let report = board_report(&app, &board, &tests);
            let shown = output == "open" || readers == "Guests";
            assert_eq!(
                report.kind == ResultKind::Passed,
                shown,
                "{output} {readers} {report}"
            );
        }
    }
}

#[test]
fn an_endless_loop_uses_up_the_fuel_and_changes_nothing() {
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import Tasks from "./main.tsx";
export const endless = test("endless", t => {
  const ada = t.owner("Ada");
  const app = Tasks({});
  return [
    ada.sends(app.count, { step: 0 }).refused("budget"),
    ada.sees(app.note, ""),
  ];
});"#;
    let report = list_test(TASKS, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A round costs 67 units, so the server's budget of 1,000,000 is enough for
/// 14,924 rounds.
#[test]
fn a_handler_has_the_budget_that_the_server_gives_it() {
    let app = r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { total: Default<number, 0> };
const count = handler<{ rounds: number }, State>(({ rounds }, s) => {
  let n = 0;
  for (let i = 0; i < rounds; i++) n = n + 1;
  s.total = n;
});
export default pattern((s: PatternState<State>) => ({ count: count(s), total: s.total }));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const budget = test("budget", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.count, { rounds: 14_800 }),
    ada.sees(app.total, 14_800),
    ada.sends(app.count, { rounds: 15_100 }).refused("budget"),
    ada.sees(app.total, 14_800),
  ];
});"#;
    let report = list_test(app, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn a_stored_row_cannot_refer_to_a_row_of_a_tab() {
    let app = r#"import {handler, pattern, type Default, type PatternState, type PerSession} from "@commonfabric/pattern-language";
interface Draft { title: string }
interface State {
  drafts: PerSession<Default<Draft[], []>>;
  saved: Default<{ draft: Draft }[], []>;
  picked: PerSession<Default<{ draft: Draft }[], []>>;
}
const save = handler<{ title: string }, State>(({ title }, s) => {
  s.drafts.push({ title });
  const draft = s.drafts.at(-1);
  if (draft === undefined) throw new Error("There is no draft.");
  s.saved.push({ draft });
});
const pick = handler<{ title: string }, State>(({ title }, s) => {
  s.drafts.push({ title });
  const draft = s.drafts.at(-1);
  if (draft === undefined) throw new Error("There is no draft.");
  s.picked.push({ draft });
});
export default pattern((s: PatternState<State>) => ({
  save: save(s), pick: pick(s), saved: s.saved.length, picked: s.picked.length,
}));"#;
    let tests = r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const rows = test("rows", t => {
  const ada = t.owner("Ada");
  const app = App({});
  return [
    ada.sends(app.save, { title: "Bread" }).refused("invalid"),
    ada.sees(app.saved, 0),
    ada.sends(app.pick, { title: "Bread" }),
    ada.sees(app.picked, 1),
  ];
});"#;
    let report = list_test(app, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

#[test]
fn an_endless_loop_in_a_function_of_a_view_refuses_the_query_of_that_view() {
    let app = r#"import {handler, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { size: Default<number, 4> };
const resize = handler<{ size: number }, State>(({ size }, s) => { s.size = size; });
function halvings(size: number): number {
  let n = 0;
  for (let rest = size; rest !== 1; rest = rest / 2) n++;
  return n;
}
export default pattern((s: PatternState<State>) => ({
  resize: resize(s), size: s.size, halvings: halvings(s.size),
}));"#;
    let tests = |size: i32, sees: &str| {
        format!(
            r#"import {{test}} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const endless = test("endless", t => {{
  const ada = t.owner("Ada");
  const app = App({{}});
  return [ada.sees(app.halvings, 2), ada.sends(app.resize, {{ size: {size} }}), {sees}];
}});"#
        )
    };
    let report = list_test(app, &tests(8, "ada.sees(app.halvings, 3)"));
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
    // Halving a negative number never gives 1.
    let report = list_test(app, &tests(-8, "ada.sees(app.halvings, 3)"));
    assert_ne!(report.kind, ResultKind::Passed, "{report}");
    assert!(report.to_string().contains("Limit"), "{report}");
}

/// An import stores each page as it arrives and converts it in the event of a
/// rule.
#[test]
fn a_rule_converts_a_stored_page_through_its_handler() {
    let source = r#"import {handler, htmlToMarkdown, once, pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { pages: Default<{ html: string }[], []>; texts: Default<{ text: string }[], []> };
const receive = handler<{ html: string }, State>(({ html }, s) => { s.pages.push({ html }); });
const convert = handler<{ html: string }, State>(({ html }, s) => { s.texts.push({ text: htmlToMarkdown(html) }); });
export default pattern((s: PatternState<State>) => {
  const convertPage = convert(s);
  return {
    receive: receive(s), convertPage, texts: s.texts,
    converted: s.pages.map(page => once(convertPage, { html: page.html })),
  };
});"#;
    let tests = r##"import {test} from "@commonfabric/pattern-language/test";
import Pages from "./main.tsx";
export const pages = test("converts each page once", t => {
  const ada = t.owner("Ada");
  const app = Pages({});
  return [
    ada.sends(app.receive, { html: "<h1>Plan</h1><p>A <b>bold</b> step<script>x()</script>" }),
    ada.sees(app.texts, [{ text: "# Plan\n\nA **bold** step" }]),
    ada.sends(app.receive, { html: "<ul><li>one<li>two</ul>" }),
    ada.sees(app.texts, [{ text: "# Plan\n\nA **bold** step" }, { text: "- one\n- two" }]),
  ];
});"##;
    let report = list_test(source, tests);
    assert_eq!(report.kind, ResultKind::Passed, "{report}");
}

/// A page stores lines, and its cards give lines of the page or of their own. Each
/// field is there in both cases. Only a line of the page can change through the page.
#[test]
fn a_page_reads_and_changes_the_lines_that_a_card_returns() {
    let source = r#"import {handler, pattern, UI, type Default, type InstanceRef, type JSX, type PatternState} from "@commonfabric/pattern-language";
interface Line { text: string; rank: number; note?: string }
interface Named { name: string }
interface Shown { texts: Line[] }
type CardInput = { lines: Line[] };
export const Card = pattern<CardInput, { texts: Line[]; named: Named[]; [UI]: JSX.Element }>((s: PatternState<CardInput>) => ({
  texts: TEXTS, named: s.lines.map(l => ({ name: l.text })), [UI]: <p>card</p>,
}));
type Page = { lines: Line[]; cards: Default<{ piece: InstanceRef<Shown> }[], []> };
const fill = handler<{}, Page>((_, s) => { for (const text of ["a", "b"]) s.lines.push({ text, rank: 2 }); });
const make = handler<{}, Page>((_, s) => { const piece: InstanceRef<Shown> = Card({ lines: GIVEN }); s.cards.push({ piece }); });
const up = handler<{}, Page>((_, s) => { for (const c of s.cards) for (const line of c.piece.texts) line.rank = line.rank + 10; });
export default pattern((s: PatternState<Page>) => ({
  fill: fill(s), make: make(s), up: up(s),
  ranks: s.lines.map(l => ({ text: l.text, rank: l.rank })),
  shown: s.cards.map(c => ({ rows: c.piece.texts.map(t => ({ text: t.text, rank: t.rank, note: t.note ?? "none" })) })),
  [UI]: <main>page</main>,
}));"#;
    let tests = |steps: &str| {
        format!(
            r#"import {{test}} from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const returned = test("reads the lines of a card", t => {{
  const ada = t.owner("Ada");
  const page = Page({{ lines: [] }});
  return [ada.sends(page.fill, {{}}), ada.sends(page.make, {{}}), {steps}];
}});"#
        )
    };
    let shared = r#"
        ada.sees(page.shown, [{ rows: [{ text: "a", rank: 2, note: "none" }, { text: "b", rank: 2, note: "none" }] }]),
        ada.sends(page.up, {}),
        ada.sees(page.ranks, [{ text: "a", rank: 12 }, { text: "b", rank: 12 }]),
        ada.sees(page.shown, [{ rows: [{ text: "a", rank: 12, note: "none" }, { text: "b", rank: 12, note: "none" }] }])"#;
    let own = r#"ada.sees(page.shown, [{ rows: [{ text: "own", rank: 5, note: "n" }] }])"#;
    for texts in [
        "s.lines",
        "s.lines.toSorted((a, b) => b.rank - a.rank)",
        "s.lines.filter(l => l.rank > 1)",
        "s.lines.toSorted((a, b) => b.rank - a.rank).slice(0, 3)",
    ] {
        for (given, steps) in [
            ("s.lines", shared),
            ("[{ text: \"own\", rank: 5, note: \"n\" }]", own),
        ] {
            let source = source.replace("TEXTS", texts).replace("GIVEN", given);
            let report = list_test(&source, &tests(steps));
            assert_eq!(report.kind, ResultKind::Passed, "{given} {texts}: {report}");
        }
    }
}
