#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};
use commonfabric_core_workloads::pattern_test::{ResultKind, run_test_plan};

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

#[test]
fn nested_instance_arguments_check_the_contract_even_when_the_handler_ignores_them() {
    let book = r#"import {handler, pattern, type InstanceRef, type PatternState, type Default} from "@commonfabric/pattern-language";
type Card = { title:string };
type State = {count:Default<number,0>};
const append = handler<{items:{piece:InstanceRef<Card>}[]}, State>((_,s)=>{s.count++;});
export const Book = pattern((s:PatternState<State>)=>({append:append(s),count:s.count}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import {Book} from "./book.tsx";
import {Note} from "./note.tsx";
export const nested = test("nested providers", t=>{
    const ada = t.owner("Ada");
    const note = Note({title:"A"});
    const book = Book({});
    return [
        ada.sends(book.append, {items:[{piece:note},{piece:book}]}).refused("not-found"),
        ada.sends(book.append, {items:[{piece:note}]}),
        ada.sees(book.count, 1)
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
fn handles_in_map_keys_and_nested_union_payloads_keep_their_enclosing_labels() {
    use commonfabric_core_exec::{Datum, Reference, Value, instances::visit_handles};
    use commonfabric_core_ir::{
        identity::Id,
        plan::{InterfaceId, LineageId, RefKind, TypeDef},
    };
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};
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
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("Ada".into())]],
            ..Default::default()
        })
        .unwrap();
    let key = Id::from_bytes([1; 32]);
    let value = Id::from_bytes([2; 32]);
    let reference = |id| Datum::new(Value::Reference(Reference::Handle(id)), public.clone());
    let payload = Datum::new(Value::Set(vec![reference(value)]), public.clone());
    let case = Datum::new(Value::Union { tag: 7, payload }, private.clone());
    let items = Datum::new(
        Value::Map(vec![(
            reference(key),
            Datum::new(Value::Some(case), public.clone()),
        )]),
        public.clone(),
    );
    let mut seen = vec![];
    visit_handles(
        &builder.finish(),
        map,
        &items,
        &public,
        &mut labels,
        &mut |id, slot, label| seen.push((id, slot, label)),
    )
    .unwrap();
    assert_eq!(
        seen,
        [(key, interface, public), (value, interface, private)]
    );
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
fn a_listing_leaves_out_the_rows_a_member_may_not_see() {
    let main = r#"import {type AllowListingSkip, type Confidential, type CurrentPrincipal,
  type Default, handler, listWithSkip, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Review { text: string; stars: number }
interface State { reviews: AllowListingSkip<Confidential<Default<Review[], []>, Own>> }
type Added = { text: Confidential<string, Own>; stars: Confidential<number, Own> };
const add = handler<Added, State>(({text, stars}, s) => { s.reviews.push({text, stars}); });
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
