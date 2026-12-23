//! What a pattern's own source lets a call into another space carry.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::across::supply::{Carried, carried};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::InstalledPlan;

const DECLARATIONS: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,
    type PerSession,type Wish,guest,UI} from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;title:string;page:(q:{at:number})=>{size:number};add:Verb<{by:number}>;post:Verb<{text:string}>}>;
type State = {
    board?:Board; other?:Board; saved:Default<number,3>; open:Default<boolean,false>;
    note:Default<string,"">; items:Default<number[],[]>;
    draft:PerSession<Default<string,"">>;
};
"#;

/// Compiles a view with the given handlers and markup, and returns what its
/// only handler that calls another instance can carry.
fn call(handlers: &str, markup: &str) -> Carried {
    call_with("", handlers, markup)
}

/// The same with more fields in the view's state.
fn call_with(state: &str, handlers: &str, markup: &str) -> Carried {
    let plan = view(state, handlers, markup);
    carried(&plan, caller(&plan), [])
}

fn view(state: &str, declarations: &str, markup: &str) -> ExecutablePlan {
    let source = format!(
        "{}{declarations}
export const View = pattern((s:PatternState<State>)=>{{
    const {{board,other}}=s;
    return {{[UI]:<div>{markup}</div>}};
}});",
        DECLARATIONS.replace("board?:Board;", &format!("board?:Board; {state}"))
    );
    let guest = [
        (
            "contract.ts",
            "export interface Contract { inputs:{saved:number};verbs:{act:void} }",
        ),
        ("index.html", "<main></main>"),
        ("guest.js", "// guest"),
    ];
    let modules = guest
        .into_iter()
        .filter(|_| source.contains("./contract.ts"))
        .map(|(name, text)| (name.into(), text.into()))
        .chain([("main.tsx".into(), source.clone())])
        .collect();
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules,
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
    let mut nested = vec![];
    for link in &compiled.links {
        let hash = PlanHash(link.plan_hash);
        let plan = InstalledPlan::install_with_imports(
            &link.plan_bytes,
            hash,
            &nested.iter().collect::<Vec<_>>(),
        );
        nested.push(plan.unwrap());
    }
    let hash = PlanHash(compiled.plan_hash);
    let imports: Vec<_> = nested.iter().collect();
    InstalledPlan::install_with_imports(&compiled.plan_bytes, hash, &imports)
        .unwrap()
        .verified()
        .executable()
        .clone()
}

/// The plan's only handler that calls another instance.
fn caller(plan: &ExecutablePlan) -> HandlerId {
    let callers: Vec<_> = plan
        .handlers
        .iter()
        .filter(|(_, def)| {
            let sends = &def.effects.sends;
            sends
                .iter()
                .any(|s| matches!(s, EventTarget::Member { .. }))
        })
        .map(|(&id, _)| id)
        .collect();
    let [caller] = callers.as_slice() else {
        panic!("expected one calling handler, found {callers:?}")
    };
    *caller
}

fn button(argument: &str) -> Carried {
    call(
        "",
        &format!("{{board!==undefined && <button onClick={{()=>board.{argument}}}>Go</button>}}"),
    )
}

/// A handler on a button, with the statement that makes the call.
fn handler(statement: &str) -> Carried {
    call(
        &format!(
            r#"const go = handler<void,State>((_,s)=>{{
                if (s.board===undefined) throw new Error("Not connected.");
                {statement}
            }});"#
        ),
        "<button onClick={go(s)}>Go</button>",
    )
}

/// A handler that calls the board with a constant.
const ADD: &str = r#"const add = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by:1});
});"#;
const EDIT: &str = "const edit = handler<{value:string},State>(({value},s)=>{s.draft=value;});";
const SEND: &str = r#"const send = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.post({text:s.draft});
    s.draft="";
});"#;

#[test]
fn a_button_carries_constants_and_the_called_instances_exports() {
    assert_eq!(button("add({by:1})"), Carried::Nothing);
    assert_eq!(button("add({by:board.n})"), Carried::Nothing);
    assert_eq!(button("add({by:board.n+1})"), Carried::Nothing);
}

#[test]
fn a_button_does_not_carry_stored_data() {
    assert_eq!(button("add({by:s.saved})"), Carried::Saved);
    assert_eq!(button("add({by:s.open?1:2})"), Carried::Saved);
    assert_eq!(button("add({by:s.items.length})"), Carried::Saved);
    assert_eq!(button("post({text:s.note})"), Carried::Saved);
    assert_eq!(button("add({by:board.n+s.saved})"), Carried::Saved);
}

#[test]
fn a_button_does_not_carry_the_exports_of_another_instance() {
    assert_eq!(
        call(
            "",
            "{board!==undefined && other!==undefined &&
                <button onClick={()=>board.add({by:other.n})}>Go</button>}",
        ),
        Carried::Saved
    );
}

/// The answer to a query depends on the question the view asked.
#[test]
fn a_button_does_not_carry_the_answer_to_a_query() {
    assert_eq!(
        button("add({by:board.page({at:s.saved}).size})"),
        Carried::Saved
    );
}

#[test]
fn a_condition_that_only_shows_the_button_is_not_carried() {
    for condition in ["board!==undefined && s.open", "s.open && board!==undefined"] {
        let markup =
            format!("{{{condition} && <button onClick={{()=>board.add({{by:1}})}}>Go</button>}}");
        assert_eq!(call("", &markup), Carried::Nothing, "{condition}");
    }
}

#[test]
fn a_button_in_either_branch_carries_the_called_instances_exports() {
    let button = "<button onClick={()=>board.add({by:board.n})}>Go</button>";
    for branches in [
        format!("s.open ? {button} : <b>Closed</b>"),
        format!("s.open ? <b>Open</b> : {button}"),
    ] {
        let markup = format!("{{board!==undefined && ({branches})}}");
        assert_eq!(call("", &markup), Carried::Nothing, "{branches}");
    }
}

#[test]
fn one_button_with_stored_data_refuses_every_button_for_the_same_verb() {
    assert_eq!(
        call(
            "",
            "{board!==undefined && <button onClick={()=>board.add({by:1})}>One</button>}
             {board!==undefined && <button onClick={()=>board.add({by:s.saved})}>Saved</button>}",
        ),
        Carried::Saved
    );
}

#[test]
fn a_handler_carries_constants_and_reports_exports() {
    assert_eq!(handler("s.board.add({by:1});"), Carried::Nothing);
    assert_eq!(handler("s.board.add({by:s.board.n});"), Carried::Exports);
}

#[test]
fn a_handler_does_not_carry_stored_data() {
    assert_eq!(handler("s.board.add({by:s.saved});"), Carried::Saved);
    assert_eq!(handler("s.board.add({by:s.saved+1});"), Carried::Saved);
    assert_eq!(handler("s.board.add({by:s.open?1:2});"), Carried::Saved);
    assert_eq!(handler("if (s.open) s.board.add({by:1});"), Carried::Saved);
    assert_eq!(handler("s.board.post({text:s.note});"), Carried::Saved);
}

#[test]
fn a_handler_does_not_carry_which_other_references_are_stored() {
    for argument in [
        "s.other===undefined?1:2",
        "s.board===s.other?1:2",
        "s.other!==undefined?s.other.n:1",
    ] {
        let statement = format!("s.board.add({{by:{argument}}});");
        assert_eq!(handler(&statement), Carried::Saved, "{argument}");
    }
    assert_eq!(
        handler("if (s.other===undefined) s.board.add({by:1});"),
        Carried::Saved
    );
    let replaced = "const main=s.board; if (s.other!==undefined) s.other=main; main.add({by:1});";
    assert_eq!(handler(replaced), Carried::Saved);
}

#[test]
fn an_event_does_not_carry_which_references_are_stored() {
    let go = r#"const go = handler<{other?:Board},State>((e,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.board.add({by:e.other===undefined?1:2});
    });"#;
    let markup = "<button onClick={()=>go(s)({other})}>Go</button>";
    assert_eq!(call(go, markup), Carried::Saved);
}

#[test]
fn a_handler_does_not_carry_required_state() {
    let go = |argument: &str| {
        let go =
            format!("const go = handler<void,State>((_,s)=>{{s.main.add({{by:{argument}}});}});");
        let state = "main:Board; second:Board; size:number; home?:Wish<number,'space','size'>;";
        call_with(state, &go, "<button onClick={go(s)}>Go</button>")
    };
    assert_eq!(go("1"), Carried::Nothing);
    for argument in [
        "s.second.n",
        "s.main.n",
        "s.size",
        "s.home??1",
        "s.home===undefined?1:2",
    ] {
        assert_eq!(go(argument), Carried::Saved, "{argument}");
    }
}

#[test]
fn a_draft_does_not_carry_which_references_are_stored() {
    let mark = r#"const mark = handler<void,State>((_,s)=>{
        s.draft=s.other===undefined?"":"set";
    });"#;
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={mark(s)}>Mark</button>
        <button onClick={send(s)}>Send</button>";
    assert_eq!(call(&format!("{EDIT}{SEND}{mark}"), markup), Carried::Saved);
}

#[test]
fn a_typed_draft_is_supplied() {
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    assert_eq!(call(&format!("{EDIT}{SEND}"), markup), Carried::Nothing);
}

#[test]
fn a_draft_that_can_hold_stored_data_is_not_supplied() {
    let copy = "const copy = handler<void,State>((_,s)=>{s.draft=s.note;});";
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={copy(s)}>Copy</button>
        <button onClick={send(s)}>Send</button>";
    assert_eq!(
        call(&format!("{EDIT}{SEND}{copy}"), markup),
        Carried::Saved,
        "another handler copies stored data into the draft"
    );
    let markup = "<cf-input value={s.note} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    assert_eq!(
        call(&format!("{EDIT}{SEND}"), markup),
        Carried::Saved,
        "the control starts with stored data"
    );
}

/// A view can choose when these events happen, by what it shows.
#[test]
fn an_event_that_nobody_caused_carries_what_the_view_shows() {
    for control in [
        "<cf-vscroll snapToBottom oncf-scroll={add(s)}><p>{s.note}</p></cf-vscroll>",
        "<div onPointerMove={add(s)}>Board</div>",
        "<cf-input value={s.draft} oncf-focus={add(s)}/>",
    ] {
        assert_eq!(call(ADD, control), Carried::Saved, "{control}");
    }
}

#[test]
fn a_press_or_an_edit_is_the_persons_act() {
    for control in [
        "<button onClick={add(s)}>Add</button>",
        "<cf-button onClick={add(s)}>Add</cf-button>",
        "<form onSubmit={add(s)}><button>Add</button></form>",
        "<input onChange={add(s)}/>",
        "<cf-input oncf-submit={add(s)}/>",
        "<cf-checkbox oncf-change={add(s)}/>",
        r#"<cf-tabs value="one" oncf-change={add(s)}><p>One</p></cf-tabs>"#,
        "<cf-collapsible oncf-toggle={add(s)}><p>More</p></cf-collapsible>",
    ] {
        assert_eq!(call(ADD, control), Carried::Nothing, "{control}");
    }
}

/// The created instance decides itself when it uses the verb.
#[test]
fn a_verb_that_a_created_instance_receives_carries_what_that_instance_shows() {
    let mut plan = view("", ADD, "<button onClick={add(s)}>Add</button>");
    let handler = caller(&plan);
    assert_eq!(carried(&plan, handler, []), Carried::Nothing);
    let input = InputId(0);
    let capture = VerbCapture { handler, input };
    let created = plan.interface.verb_captures.entry(SubPlanUseId(0));
    created.or_default().insert(input, capture);
    assert_eq!(carried(&plan, handler, []), Carried::Saved);
}

/// A guest's code receives stored data and sends events when it likes.
#[test]
fn a_guest_carries_what_the_view_gives_it() {
    let declarations = format!(
        r#"import type {{Contract}} from "./contract.ts";
        const Board3D = guest<Contract>({{document:"./index.html",script:"./guest.js"}});{ADD}"#
    );
    let markup = r#"<Board3D saved={s.saved} onAct={add(s)} title="Board"/>"#;
    assert_eq!(call(&declarations, markup), Carried::Saved);
}

/// The nested component decides itself when it uses the verb.
#[test]
fn a_verb_that_a_nested_component_receives_carries_what_that_component_shows() {
    let declarations = r#"const add = handler<{},State>((_,s)=>{
            if (s.board===undefined) throw new Error("Not connected.");
            s.board.add({by:1});
        });
        const Child = pattern((s:PatternState<{act:Verb<{}>}>)=>({
            [UI]:<button onClick={()=>s.act({})}>Go</button>
        }));"#;
    assert_eq!(call(declarations, "<Child act={add(s)}/>"), Carried::Saved);
}

#[test]
fn a_nested_component_does_not_change_what_other_verbs_carry() {
    let child = "const Child = pattern((s:PatternState<{size:number}>)=>({[UI]:<p>{s.size}</p>}));";
    let markup = "<Child size={s.saved}/><button onClick={add(s)}>Add</button>";
    assert_eq!(call(&format!("{ADD}{child}"), markup), Carried::Nothing);
}

#[test]
fn a_draft_stays_typed_in_a_view_with_tabs() {
    let choose = "const choose = handler<{value:string},State>(({value},s)=>{s.tab=value;});";
    let markup = r#"<cf-tabs value={s.tab} oncf-change={choose(s)}>
            <cf-tab-list><cf-tab value="a">A</cf-tab><cf-tab value="b">B</cf-tab></cf-tab-list>
        </cf-tabs>
        <cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>"#;
    let state = r#"tab:PerSession<Default<string,"a">>;"#;
    let handlers = format!("{EDIT}{SEND}{choose}");
    assert_eq!(call_with(state, &handlers, markup), Carried::Nothing);
}

/// A link that the view shows can put stored data into its own address.
#[test]
fn a_draft_from_the_address_of_the_page_is_not_supplied() {
    let markup = r#"<cf-url-param name="note" value={s.draft} oncf-change={edit(s)}/>
        <button onClick={send(s)}>Send</button>"#;
    assert_eq!(call(&format!("{EDIT}{SEND}"), markup), Carried::Saved);
}

/// Whoever creates an instance chooses the values of its inputs.
#[test]
fn a_draft_that_the_instance_was_created_with_is_not_supplied() {
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    let plan = view("", &format!("{EDIT}{SEND}"), markup);
    let inputs = |scope| {
        let of_scope = plan
            .inputs
            .iter()
            .filter(move |(_, def)| def.scope == scope);
        of_scope.map(|(&input, _)| input).collect::<Vec<_>>()
    };
    let session = inputs(Some(Scope::PerSession));
    assert!(!session.is_empty());
    for input in session {
        assert_eq!(carried(&plan, caller(&plan), [input]), Carried::Saved);
    }
    let others = inputs(None);
    assert!(!others.is_empty());
    assert_eq!(carried(&plan, caller(&plan), others), Carried::Nothing);
}
