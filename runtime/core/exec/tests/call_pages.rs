//! What a page can send to a handler, by the source of its pattern.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::across::page::{Page, Supply, page};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::InstalledPlan;

const DECLARATIONS: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,
    type PerSession,UI} from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;title:string;page:(q:{at:number})=>{size:number};add:Verb<{by:number}>;post:Verb<{text:string}>}>;
type State = {
    board?:Board; other?:Board; saved:Default<number,3>; open:Default<boolean,false>;
    note:Default<string,"">; items:Default<number[],[]>;
    draft:PerSession<Default<string,"">>;
};
"#;

/// Compiles a view with the given handlers and markup, and returns what its
/// page can send to its only handler that calls another instance.
fn sent(handlers: &str, markup: &str) -> Page {
    let plan = view("", handlers, markup);
    page(&plan, caller(&plan), [])
}

fn argument(handlers: &str, markup: &str) -> Supply {
    sent(handlers, markup).argument
}

/// Whether the session's fields can hold data of the view's space.
fn session_stored(handlers: &str, markup: &str) -> bool {
    sent(handlers, markup).session_stored
}

fn stored() -> Supply {
    Supply {
        stored: true,
        ..Default::default()
    }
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

/// The argument of a button that calls the board itself.
fn button(argument: &str) -> Supply {
    self::argument(
        "",
        &format!("{{board!==undefined && <button onClick={{()=>board.{argument}}}>Go</button>}}"),
    )
}

/// How many instances' exports the argument can hold, if it has no other data.
fn exports(supply: Supply) -> usize {
    assert!(!supply.stored, "{supply:?}");
    supply.exports.len()
}

/// A handler that calls the board with a constant.
const ADD: &str = r#"const add = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by:1});
});"#;
/// A handler that passes on the value of its event.
const PASS: &str = r#"const pass = handler<{by:number},State>(({by},s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by});
});"#;
const EDIT: &str = "const edit = handler<{value:string},State>(({value},s)=>{s.draft=value;});";
const SEND: &str = r#"const send = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.post({text:s.draft});
    s.draft="";
});"#;

#[test]
fn a_button_sends_constants_and_exports() {
    assert_eq!(button("add({by:1})"), Supply::default());
    assert_eq!(exports(button("add({by:board.n})")), 1);
    assert_eq!(exports(button("add({by:board.n+1})")), 1);
}

#[test]
fn a_button_sends_stored_data() {
    for argument in [
        "add({by:s.saved})",
        "add({by:s.open?1:2})",
        "add({by:s.items.length})",
        "post({text:s.note})",
        "add({by:board.n+s.saved})",
    ] {
        assert!(button(argument).stored, "{argument}");
    }
}

#[test]
fn a_button_sends_stored_data_through_a_handler_of_the_view() {
    let press = |by: &str| {
        let markup = format!("<button onClick={{()=>pass(s)({{by:{by}}})}}>Go</button>");
        argument(PASS, &markup)
    };
    assert_eq!(press("1"), Supply::default());
    assert_eq!(press("s.saved"), stored());
}

#[test]
fn a_button_tells_the_exports_of_each_instance_apart() {
    let supply = argument(
        "",
        "{board!==undefined && other!==undefined &&
            <button onClick={()=>board.add({by:other.n+board.n})}>Go</button>}",
    );
    assert_eq!(exports(supply), 2);
}

/// The answer to a query depends on the question the view asked.
#[test]
fn the_answer_to_a_query_counts_as_stored_data() {
    assert!(button("add({by:board.page({at:s.saved}).size})").stored);
}

#[test]
fn a_condition_that_only_shows_the_button_does_not_count() {
    for condition in ["board!==undefined && s.open", "s.open && board!==undefined"] {
        let markup =
            format!("{{{condition} && <button onClick={{()=>board.add({{by:1}})}}>Go</button>}}");
        assert_eq!(argument("", &markup), Supply::default(), "{condition}");
    }
}

#[test]
fn a_button_in_either_branch_sends_the_boards_exports() {
    let button = "<button onClick={()=>board.add({by:board.n})}>Go</button>";
    for branches in [
        format!("s.open ? {button} : <b>Closed</b>"),
        format!("s.open ? <b>Open</b> : {button}"),
    ] {
        let markup = format!("{{board!==undefined && ({branches})}}");
        assert_eq!(exports(argument("", &markup)), 1, "{branches}");
    }
}

/// The host sees the handler of an event, but not which button sent it.
#[test]
fn one_button_with_stored_data_counts_for_every_button_of_the_verb() {
    let supply = argument(
        "",
        "{board!==undefined && <button onClick={()=>board.add({by:1})}>One</button>}
         {board!==undefined && <button onClick={()=>board.add({by:s.saved})}>Saved</button>}",
    );
    assert!(supply.stored);
}

#[test]
fn an_event_shows_which_references_are_stored() {
    let go = r#"const go = handler<{other?:Board},State>((e,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.board.add({by:e.other===undefined?1:2});
    });"#;
    let markup = "<button onClick={()=>go(s)({other})}>Go</button>";
    assert_eq!(argument(go, markup), stored());
}

#[test]
fn a_draft_does_not_hide_which_references_are_stored() {
    let mark = r#"const mark = handler<void,State>((_,s)=>{
        s.draft=s.other===undefined?"":"set";
    });"#;
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={mark(s)}>Mark</button>
        <button onClick={send(s)}>Send</button>";
    assert!(session_stored(&format!("{EDIT}{SEND}{mark}"), markup));
}

#[test]
fn a_typed_draft_is_supplied() {
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    assert!(!session_stored(&format!("{EDIT}{SEND}"), markup));
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        {board!==undefined && <button onClick={()=>board.post({text:s.draft})}>Send</button>}";
    assert_eq!(argument(EDIT, markup), Supply::default());
}

#[test]
fn a_draft_that_can_hold_stored_data_is_not_supplied() {
    let copy = "const copy = handler<void,State>((_,s)=>{s.draft=s.note;});";
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={copy(s)}>Copy</button>
        <button onClick={send(s)}>Send</button>";
    assert!(
        session_stored(&format!("{EDIT}{SEND}{copy}"), markup),
        "another handler copies stored data into the draft"
    );
    let direct = markup.replace(
        "<button onClick={send(s)}>Send</button>",
        "{board!==undefined && <button onClick={()=>board.post({text:s.draft})}>Send</button>}",
    );
    assert_eq!(argument(&format!("{EDIT}{copy}"), &direct), stored());
    let markup = "<cf-input value={s.note} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    assert!(
        session_stored(&format!("{EDIT}{SEND}"), markup),
        "the control starts with stored data"
    );
}

/// The nested component decides itself what it sends to the verb.
#[test]
fn a_verb_that_a_nested_component_receives_can_get_stored_data() {
    let child = r#"const Child = pattern((s:PatternState<{size:number;act:Verb<{by:number}>}>)=>({
        [UI]:<button onClick={()=>s.act({by:s.size})}>Go</button>
    }));"#;
    let markup = "<Child size={s.saved} act={pass(s)}/>";
    assert_eq!(argument(&format!("{PASS}{child}"), markup), stored());
}

#[test]
fn a_nested_component_does_not_change_what_the_view_sends() {
    let child = "const Child = pattern((s:PatternState<{size:number}>)=>({[UI]:<p>{s.size}</p>}));";
    let markup = "<Child size={s.saved}/>
        {board!==undefined && <button onClick={()=>board.add({by:1})}>Go</button>}";
    assert_eq!(argument(child, markup), Supply::default());
    let markup = "<Child size={s.saved}/>
        <cf-input value={s.draft} oncf-input={edit(s)}/>
        <button onClick={send(s)}>Send</button>";
    assert!(!session_stored(&format!("{EDIT}{SEND}{child}"), markup));
}

/// The created instance decides itself what it sends to the verb.
#[test]
fn a_verb_that_a_created_instance_receives_can_get_stored_data() {
    let markup = "<button onClick={()=>pass(s)({by:1})}>Add</button>";
    let mut plan = view("", PASS, markup);
    let handler = caller(&plan);
    assert_eq!(page(&plan, handler, []).argument, Supply::default());
    let input = InputId(0);
    let capture = VerbCapture { handler, input };
    let created = plan.interface.verb_captures.entry(SubPlanUseId(0));
    created.or_default().insert(input, capture);
    assert_eq!(page(&plan, handler, []).argument, stored());
}

#[test]
fn an_event_without_a_value_sends_nothing() {
    for control in [
        "<button onClick={add(s)}>{s.note}</button>",
        "<cf-vscroll snapToBottom oncf-scroll={add(s)}><p>{s.note}</p></cf-vscroll>",
        "<cf-input value={s.note} oncf-focus={add(s)}/>",
    ] {
        assert_eq!(argument(ADD, control), Supply::default(), "{control}");
    }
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
    let plan = view(state, &format!("{EDIT}{SEND}{choose}"), markup);
    assert!(!page(&plan, caller(&plan), []).session_stored);
}

/// A link that the view shows can put stored data into its own address.
#[test]
fn a_draft_from_the_address_of_the_page_is_not_supplied() {
    let markup = r#"<cf-url-param name="note" value={s.draft} oncf-change={edit(s)}/>
        <button onClick={send(s)}>Send</button>"#;
    assert!(session_stored(&format!("{EDIT}{SEND}"), markup));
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
        assert!(page(&plan, caller(&plan), [input]).session_stored);
    }
    let others = inputs(None);
    assert!(!others.is_empty());
    assert!(!page(&plan, caller(&plan), others).session_stored);
}
