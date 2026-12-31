//! What a page can send to a handler, by the source of its pattern.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_exec::across::page::{Inputs, Page, page};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::InstalledPlan;

const DECLARATIONS: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,
    type PerSession,type Text,type Writable,myRole,UI} from "@commonfabric/pattern-language";
type Room = InstanceRef<{n:number;join:Verb<{by:number}>}>;
type Board = InstanceRef<{n:number;title:string;items:{id:number}[];rooms:{room:Room;id:number}[];
    page:(q:{at:number})=>{size:number};add:Verb<{by:number}>;post:Verb<{text:string}>}>;
type State = {
    main:Board; board?:Board; other?:Board; saved:Default<number,3>; open:Default<boolean,false>;
    note:Default<string,"">; items:Default<number[],[]>; boards:Default<{board:Board}[],[]>;
    draft:PerSession<Default<string,"">>; tab:PerSession<Default<string,"a">>;
    pick?:PerSession<string>; marks:PerSession<Default<string[],[]>>;
    pad:PerSession<Writable<Default<Text,"">>>;
};
"#;

struct View {
    plan: ExecutablePlan,
    lock: PlanLock,
    inputs: Inputs,
}

impl View {
    /// Compiles a view with the given handlers and markup.
    fn new(declarations: &str, markup: &str) -> Self {
        Self::with(declarations, "", markup)
    }

    /// Compiles a view that also has the statements in `body`.
    fn with(declarations: &str, body: &str, markup: &str) -> Self {
        Self::exporting(declarations, body, "", markup)
    }

    /// Compiles a view that also has the given exports.
    fn exporting(declarations: &str, body: &str, exports: &str, markup: &str) -> Self {
        let source = format!(
            "{DECLARATIONS}{declarations}
export const View = pattern((s:PatternState<State>)=>{{
    const {{board,other,main}}=s;
    {body}
    return {{{exports}[UI]:<div>{markup}</div>}};
}});"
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
            let imports: Vec<_> = nested.iter().collect();
            let plan = InstalledPlan::install_with_imports(&link.plan_bytes, hash, &imports);
            nested.push(plan.unwrap());
        }
        let hash = PlanHash(compiled.plan_hash);
        let imports: Vec<_> = nested.iter().collect();
        let plan = InstalledPlan::install_with_imports(&compiled.plan_bytes, hash, &imports);
        let plan = plan.unwrap().verified().executable().clone();
        let lock = compiled.updated_lock;
        let exports = lock.exports.active.iter();
        let owners = Inputs::owners(exports.map(|(path, &id)| (path.as_str(), id)));
        let mut view = Self {
            plan,
            lock,
            inputs: Inputs {
                owners,
                ..Default::default()
            },
        };
        for name in ["main", "board", "other", "saved", "note", "draft", "tab"] {
            let (input, place) = (view.input(name), view.field(name));
            view.inputs.places.insert(input, place);
        }
        view
    }

    fn input(&self, name: &str) -> InputId {
        InputId(self.lock.exports.active[&format!("input:entry#View.{name}")])
    }

    /// The field that holds a part of the state.
    fn field(&self, name: &str) -> FieldUse {
        let relations = self.lock.relations.active.iter();
        let mut relations = relations.filter(|(path, _)| path.starts_with("entry#View/"));
        relations
            .find_map(|(_, &relation)| {
                let &field = self.lock.fields.get(&relation)?.active.get(name)?;
                Some(FieldUse {
                    relation: RelationId(relation),
                    field: FieldId(field),
                })
            })
            .unwrap_or_else(|| panic!("no field for {name}"))
    }

    /// What the page can send to the only handler that calls an instance.
    fn page(&self) -> Page {
        page(&self.plan, &self.inputs, caller(&self.plan))
    }
}

/// Whether the event's argument can hold data of the view's space.
fn argument(handlers: &str, markup: &str) -> bool {
    View::new(handlers, markup).page().argument
}

/// Whether the draft can hold data of the view's space.
fn draft(handlers: &str, markup: &str) -> bool {
    let view = View::new(handlers, markup);
    view.page().session.contains(&view.field("draft"))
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

/// Whether a button that calls the board itself can send data of its space.
fn button(argument: &str) -> bool {
    self::argument(
        "",
        &format!("{{board!==undefined && <button onClick={{()=>board.{argument}}}>Go</button>}}"),
    )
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
/// A handler that calls the instance that its event names.
const GO: &str = "const go = handler<{to:Board;by:number},State>(({to,by},_)=>{to.add({by});});";
const EDIT: &str = "const edit = handler<{value:string},State>(({value},s)=>{s.draft=value;});";
const SEND: &str = r#"const send = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.post({text:s.draft});
    s.draft="";
});"#;
/// A handler that makes the view name another board.
const CONNECT: &str = "const connect = handler<{to:Board},State>(({to},s)=>{s.board=to;});";
/// A control for the draft and a button that sends it.
const DRAFT: &str = "<cf-input value={s.draft} oncf-input={edit(s)}/>
    <button onClick={send(s)}>Send</button>";

#[test]
fn a_button_sends_constants_and_exports_of_the_called_instance() {
    for argument in [
        "add({by:1})",
        "add({by:board.n})",
        "add({by:board.n+1})",
        "post({text:board.title})",
        "add({by:board.page({at:1}).size})",
        "add({by:board.items.length})",
        "add({by:board.items.filter(i=>i.id>1).length})",
        "add({by:board.items.find(i=>i.id===1)?.id ?? 0})",
    ] {
        assert!(!button(argument), "{argument}");
    }
}

#[test]
fn a_button_sends_stored_data() {
    for argument in [
        "add({by:s.saved})",
        "add({by:s.open?1:2})",
        "add({by:s.items.length})",
        "post({text:s.note})",
        "add({by:board.n+s.saved})",
        // The answer to a query depends on the question the view asked.
        "add({by:board.page({at:s.saved}).size})",
        "add({by:board.items.filter(i=>i.id>s.saved).length})",
    ] {
        assert!(button(argument), "{argument}");
    }
}

#[test]
fn a_button_sends_stored_data_through_a_handler_of_the_view() {
    for (by, stored) in [("1", false), ("board?.n ?? 0", false), ("s.saved", true)] {
        let markup = format!("<button onClick={{()=>pass(s)({{by:{by}}})}}>Go</button>");
        assert_eq!(argument(PASS, &markup), stored, "{by}");
    }
}

/// Which instance a second reference names is data of the view's space.
#[test]
fn an_export_of_another_instance_counts_as_stored_data() {
    let markup = "{board!==undefined && other!==undefined &&
        <button onClick={()=>board.add({by:other.n+board.n})}>Go</button>}";
    assert!(argument("", markup));
}

#[test]
fn a_button_beside_each_row_of_the_called_instance_sends_its_exports() {
    let list = |rows: &str, call: &str, shown: &str| {
        let markup = format!("{{{rows}.map(i=><button onClick={{()=>{call}}}>{shown}</button>)}}");
        argument("", &markup)
    };
    for (rows, call, stored) in [
        ("main.items", "main.add({by:i.id})", false),
        ("main.items", "main.add({by:1})", false),
        ("main.items.filter(i=>i.id>1)", "main.add({by:i.id})", false),
        ("main.items.slice(0,3)", "main.add({by:i.id})", false),
        ("main.rooms", "i.room.join({by:1})", false),
        // The reference in each row does not decide which rows there are.
        ("main.rooms.slice(0,3)", "main.add({by:i.id})", false),
        (
            "main.rooms.toSorted((a,b)=>a.id-b.id)",
            "main.add({by:i.id})",
            false,
        ),
        (
            "main.rooms.toSorted((a,b)=>a.room.n-b.room.n)",
            "main.add({by:i.id})",
            true,
        ),
        ("main.items", "main.add({by:i.id+s.saved})", true),
        ("main.items", "main.add({by:s.saved})", true),
        // Which rows have a button depends on stored data.
        (
            "main.items.filter(i=>i.id===s.saved)",
            "main.add({by:i.id})",
            true,
        ),
        ("s.items", "main.add({by:i})", true),
        ("s.items.filter(n=>main.n>0)", "main.add({by:i})", true),
        ("main.rooms", "i.room.join({by:s.saved})", true),
        // The room can be in any space, also in that of the view.
        ("main.rooms", "i.room.join({by:main.n})", true),
        ("main.rooms", "main.add({by:i.room.n})", true),
    ] {
        assert_eq!(list(rows, call, "Go"), stored, "{rows} {call}");
    }
    let shown = |shown: &str| list("main.items", "main.add({by:i.id})", shown);
    assert!(!shown("{s.note}"), "the button only shows the note");
}

/// The rows of one query come from a chain of functions.
#[test]
fn a_condition_holds_only_in_the_function_that_it_is_in() {
    let markup = "{main.items.map(i=>({v:s.open?i.id:s.saved})).map(r=>
        s.open && <button onClick={()=>main.add({by:r.v})}>Go</button>)}";
    assert!(argument("", markup));
}

/// The page shows one row, and other rows decide which one that is.
#[test]
fn a_row_that_other_rows_decide_holds_what_they_hold() {
    let press = |other: &str| {
        let markup = format!(
            "{{main.items
                .map(i=>{{const c=i.id>1; return {{show:c,key:c?i.id:{other},id:i.id}};}})
                .toSorted((a,b)=>a.key-b.key).slice(0,1)
                .map(r=>r.show && <button onClick={{()=>main.add({{by:r.id}})}}>Go</button>)}}"
        );
        argument("", &markup)
    };
    assert!(press("s.saved"));
    assert!(!press("0"));
}

#[test]
fn the_number_of_rows_depends_on_what_made_them() {
    let press = |rows: &str, by: &str| {
        let body = format!("const rows={rows}.map(()=>({{v:1}}));");
        let markup =
            format!("{{rows.map(r=><button onClick={{()=>main.add({{by:{by}}})}}>Go</button>)}}");
        View::with("", &body, &markup).page().argument
    };
    assert!(press("s.boards", "rows.length"));
    assert!(press("main.items.filter(i=>i.id>s.saved)", "rows.length"));
    assert!(!press("main.items", "rows.length"));
    assert!(!press("main.items", "r.v"));
    assert!(!press("s.boards", "r.v"));
}

#[test]
fn a_button_beside_each_stored_reference_can_send_a_constant() {
    let markup = "{s.boards.map(e=><button onClick={()=>e.board.add({by:1})}>Go</button>)}";
    assert!(!argument("", markup));
}

#[test]
fn a_condition_that_only_shows_the_button_does_not_count() {
    for condition in ["board!==undefined && s.open", "s.open && board!==undefined"] {
        let markup =
            format!("{{{condition} && <button onClick={{()=>board.add({{by:1}})}}>Go</button>}}");
        assert!(!argument("", &markup), "{condition}");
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
        assert!(!argument("", &markup), "{branches}");
    }
}

/// The host sees the handler of an event, but not which button sent it.
#[test]
fn one_button_with_stored_data_counts_for_every_button_of_the_verb() {
    let markup = "{board!==undefined && <button onClick={()=>board.add({by:1})}>One</button>}
        {board!==undefined && <button onClick={()=>board.add({by:s.saved})}>Saved</button>}";
    assert!(argument("", markup));
}

#[test]
fn buttons_can_send_different_instances_their_own_exports() {
    let markup = "{board!==undefined && <button onClick={()=>board.add({by:board.n})}>One</button>}
        {other!==undefined && <button onClick={()=>other.add({by:other.n})}>Other</button>}";
    assert!(!argument("", markup));
}

/// An event names the instance that its handler calls.
#[test]
fn an_event_that_names_one_of_two_instances_cannot_send_the_exports_of_one() {
    let press = |event: &str| {
        let markup = format!(
            "{{board!==undefined && other!==undefined &&
            <button onClick={{()=>go(s)({event})}}>Go</button>}}"
        );
        argument(GO, &markup)
    };
    assert!(!press("{to:other,by:other.n}"));
    assert!(press("{to:other,by:board.n}"));
    assert!(press("{to:s.open?board:other,by:other.n}"));
    let markup = "{s.boards.map(e=>
        <button onClick={()=>go(s)({to:s.open?main:e.board,by:main.n})}>Go</button>)}";
    assert!(
        argument(GO, markup),
        "a stored list holds the other instance"
    );
}

/// Only the reference itself needs no label, not what is sent beside it.
#[test]
fn an_event_can_hold_the_called_instance_beside_stored_data() {
    let go = "const go = handler<{to:{board:Board;by:number}},State>(({to},_)=>{
        to.board.add({by:to.by});
    });";
    let markup = "<button onClick={()=>go(s)({to:{board:main,by:s.saved}})}>Go</button>";
    assert!(argument(go, markup));
}

/// The event names one instance, and its handler calls another that the first
/// one's export names.
#[test]
fn a_handler_can_call_an_instance_that_an_export_names() {
    let go = "const go = handler<{to:Board;by:number},State>(({to,by},_)=>{
        const first=to.rooms.at(0);
        if (first!==undefined) first.room.join({by});
    });";
    let markup = "<button onClick={()=>go(s)({to:main,by:main.n})}>Go</button>";
    assert!(argument(go, markup));
    assert!(!argument(GO, markup));
}

#[test]
fn an_event_shows_which_references_are_stored() {
    let go = r#"const go = handler<{other?:Board},State>((e,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.board.add({by:e.other===undefined?1:2});
    });"#;
    let markup = "<button onClick={()=>go(s)({other})}>Go</button>";
    assert!(argument(go, markup));
}

/// Twelve steps make a value with thousands of parts.
#[test]
fn a_value_with_many_parts_counts_as_a_whole() {
    let press = |steps: usize, by: &str| {
        let mut body = "const a0={l:s.saved,r:1};".to_owned();
        for step in 0..steps {
            body += &format!("const a{}={{l:a{step},r:a{step}}};", step + 1);
        }
        let markup = format!("<button onClick={{()=>pass(s)({{by:{by}}})}}>Go</button>");
        View::with(PASS, &body, &markup).page().argument
    };
    assert!(!press(1, "a1.l.r"));
    assert!(press(1, "a1.r.l"));
    assert!(press(12, "a12.l.r.l.r.l.r.l.r.l.r.l.r.r"));
}

#[test]
fn a_collection_holds_what_a_loop_puts_into_it() {
    let press = |items: &str| {
        let body = format!(
            "const m=new Map<string,number>();
            for (const i of {items}) m.set(\"all\",i);"
        );
        let markup = r#"<button onClick={()=>pass(s)({by:m.get("all")??0})}>Go</button>"#;
        View::with(PASS, &body, markup).page().argument
    };
    assert!(press("s.items"));
    assert!(!press("[1,2]"));
}

/// A branch can read more than the values that it receives.
#[test]
fn a_collection_holds_what_a_branch_reads() {
    let press = |value: &str| {
        let body = format!(
            r#"const m=new Map<string,number>();
            if (main.n>0) m.set("role",{value});"#
        );
        let markup = r#"<button onClick={()=>main.add({by:m.get("role")??0})}>Go</button>"#;
        View::with("", &body, markup).page().argument
    };
    assert!(press(r#"myRole()==="owner"?1:2"#));
    assert!(!press("main.n"));
}

#[test]
fn a_typed_draft_is_supplied() {
    assert!(!draft(&format!("{EDIT}{SEND}"), DRAFT));
    let markup = "<cf-input value={s.draft} oncf-input={edit(s)}/>
        {board!==undefined && <button onClick={()=>board.post({text:s.draft})}>Send</button>}";
    assert!(!argument(EDIT, markup));
}

#[test]
fn a_draft_that_can_hold_stored_data_is_not_supplied() {
    let copy = "const copy = handler<void,State>((_,s)=>{s.draft=s.note;});";
    let handlers = format!("{EDIT}{SEND}{copy}");
    let markup = format!("{DRAFT}<button onClick={{copy(s)}}>Copy</button>");
    assert!(
        draft(&handlers, &markup),
        "another handler copies stored data into the draft"
    );
    let direct = markup.replace(
        "<button onClick={send(s)}>Send</button>",
        "{board!==undefined && <button onClick={()=>board.post({text:s.draft})}>Send</button>}",
    );
    assert!(argument(&format!("{EDIT}{copy}"), &direct));
    let shown = DRAFT.replace("value={s.draft}", "value={s.note}");
    assert!(
        draft(&format!("{EDIT}{SEND}"), &shown),
        "the control starts with stored data"
    );
}

#[test]
fn a_draft_that_another_instance_can_fill_is_not_supplied() {
    let clear = r#"const clear = handler<void,State>((_,s)=>{s.draft="";});"#;
    // Without a mark, this handler changes the draft and calls nothing.
    let choose = r#"const choose = handler<void,State>((_,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        if (s.marks.length===0) { s.draft="none"; return; }
        s.board.post({text:s.draft}); s.draft="";
    });"#;
    for (more, exports, stored) in [
        ("", "", false),
        ("", "edit:edit(s),", true),
        // The host knows when another instance has called this one, which then
        // makes a call itself. Otherwise the page cleared the draft.
        ("", "send:send(s),", false),
        ("", "edit:edit(s),send:send(s),", true),
        (clear, "send:send(s),clear:clear(s),", true),
    ] {
        let view = View::exporting(&format!("{EDIT}{SEND}{more}"), "", exports, DRAFT);
        let session = view.page().session;
        assert_eq!(session.contains(&view.field("draft")), stored, "{exports}");
    }
    let mut view = View::exporting(&format!("{EDIT}{SEND}"), "", "send:send(s),", DRAFT);
    view.inputs.given = [view.field("draft")].into();
    assert!(view.page().session.contains(&view.field("draft")));
    // The event can name the called instance.
    let give = r#"const give = handler<{to:Board},State>(({to},s)=>{
        to.post({text:s.draft}); s.draft="";
    });"#;
    for (handler, button, exports, stored) in [
        (choose, "choose(s)", "", false),
        (choose, "choose(s)", "choose:choose(s),", true),
        (give, "()=>give(s)({to:main})", "", false),
        (give, "()=>give(s)({to:main})", "give:give(s),", false),
    ] {
        let markup = DRAFT.replace("send(s)", button);
        let view = View::exporting(&format!("{EDIT}{handler}"), "", exports, &markup);
        let session = view.page().session;
        assert_eq!(session.contains(&view.field("draft")), stored, "{exports}");
    }
}

#[test]
fn stored_data_in_one_field_of_the_session_does_not_count_for_another() {
    let show = "const show = handler<void,State>((_,s)=>{s.tab=s.note;});";
    let markup = format!("{DRAFT}<button onClick={{show(s)}}>Show</button>");
    let view = View::new(&format!("{EDIT}{SEND}{show}"), &markup);
    assert_eq!(view.page().session, [view.field("tab")].into());
    // The draft can then come from the other field.
    let copy = "const copy = handler<void,State>((_,s)=>{s.draft=s.tab;});";
    let markup = format!("{markup}<button onClick={{copy(s)}}>Copy</button>");
    assert!(draft(&format!("{EDIT}{SEND}{show}{copy}"), &markup));
}

#[test]
fn a_draft_can_start_with_an_export_of_the_called_instance() {
    for (name, stored) in [("board", false), ("other", true)] {
        let start = format!(
            r#"const start = handler<void,State>((_,s)=>{{
                if (s.{name}===undefined) throw new Error("Not connected.");
                s.draft=s.{name}.title;
            }});"#
        );
        let markup = format!("{DRAFT}<button onClick={{start(s)}}>Edit</button>");
        let handlers = format!("{EDIT}{SEND}{start}");
        assert_eq!(draft(&handlers, &markup), stored, "{name}");
    }
}

/// The draft keeps the text of the first board when the view gets another one.
#[test]
fn a_draft_can_hold_an_export_of_an_instance_that_the_view_named_before() {
    let start = r#"const start = handler<void,State>((_,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.draft=s.board.title;
    });"#;
    let markup = format!(
        "{DRAFT}<button onClick={{start(s)}}>Edit</button>
        {{other!==undefined && <button onClick={{()=>connect(s)({{to:other}})}}>Switch</button>}}"
    );
    assert!(draft(&format!("{EDIT}{SEND}{start}{CONNECT}"), &markup));
    let typed = markup.replace("<button onClick={start(s)}>Edit</button>", "");
    assert!(!draft(&format!("{EDIT}{SEND}{CONNECT}"), &typed));
    // The handler that clears the draft reads the board, but copies nothing.
    let send = SEND.replace(
        "s.board.post",
        r#"if (s.board.n>9) throw new Error("Full."); s.board.post"#,
    );
    assert!(!draft(&format!("{EDIT}{send}{CONNECT}"), &typed));
}

/// A constant tells what decided that the handler stores it.
#[test]
fn a_draft_can_hold_a_constant_that_an_export_chose() {
    let press = |body: &str, by: &str| {
        let check = r#"const check = (n:number)=>{ if (n>9) throw new Error("Full."); };"#;
        let tag =
            format!("{check} const tag = handler<{{by:number}},State>(({{by}},s)=>{{{body}}});");
        let markup = format!("{DRAFT}<button onClick={{()=>tag(s)({{by:{by}}})}}>Tag</button>");
        draft(&format!("{EDIT}{SEND}{tag}"), &markup)
    };
    for (body, stored) in [
        (
            r#"if (s.main.n>9) s.draft="full"; else s.draft="open";"#,
            true,
        ),
        (r#"if (s.main.n>9) return; s.draft="open";"#, true),
        (r#"s.draft=s.main.n>9?"full":"open";"#, true),
        // The draft stays as it was if the handler throws.
        (
            r#"if (s.main.n>9) throw new Error("Full."); s.draft="open";"#,
            true,
        ),
        (
            r#"s.draft="open"; if (s.saved>9) throw new Error("Full.");"#,
            true,
        ),
        (r#"check(s.saved); s.draft="open";"#, true),
        (r#"check(1); s.draft="open";"#, false),
        (r#"if (s.saved>9) check(1); s.draft="open";"#, true),
        (r#"const n=s.main.n; s.draft="open";"#, false),
        (r#"s.draft="open"; s.tab=s.note;"#, false),
        (
            r#"if (s.saved>9) s.tab="full"; else s.tab="open"; s.draft="open";"#,
            false,
        ),
        // A local value, and one that is chosen inside a loop.
        (r#"let v="open"; if (s.saved>9) v="full"; s.draft=v;"#, true),
        (
            r#"for (const i of s.items) if (i>9) return; s.draft="open";"#,
            true,
        ),
        (
            r#"for (const i of s.items) { if (i>9) s.draft="open"; }"#,
            true,
        ),
        (
            r#"for (const i of s.items) { if (i>9) s.tab="open"; } s.draft="open";"#,
            false,
        ),
        (
            r#"for (const mark of s.marks) if (mark==="") return; s.draft="open";"#,
            false,
        ),
        (
            r#"s.draft="open"; if (s.saved>9) return; s.tab="open";"#,
            false,
        ),
        // Only the second turn of the loop adds stored data.
        (
            r#"const n=[1,2].reduce((sum,i)=>sum+i*s.saved,0); s.draft=`${n}`;"#,
            true,
        ),
        (r#"if (s.draft==="") s.draft="open";"#, false),
    ] {
        assert_eq!(press(body, "1"), stored, "{body}");
    }
    for body in [
        r#"if (by>9) s.draft="full";"#,
        r#"if (by>9) throw new Error("Full."); s.draft="open";"#,
    ] {
        assert!(press(body, "main.n"), "{body}");
        assert!(!press(body, "1"), "{body}");
    }
}

#[test]
fn a_draft_can_tell_which_case_an_event_had() {
    let tag = r#"type Kind={kind:"a"}|{kind:"b"};
    const tag = handler<{item:Kind},State>(({item},s)=>{
        switch (item.kind) {
            case "a": s.draft="first"; break;
            case "b": s.draft="second"; break;
        }
    });"#;
    for (item, stored) in [
        (r#"{kind:"a"}"#, false),
        (r#"s.saved>9?{kind:"a"}:{kind:"b"}"#, true),
    ] {
        let markup = format!("{DRAFT}<button onClick={{()=>tag(s)({{item:{item}}})}}>Tag</button>");
        assert_eq!(
            draft(&format!("{EDIT}{SEND}{tag}"), &markup),
            stored,
            "{item}"
        );
    }
}

/// Whether a handler ran a call is no news to the instance that it called.
#[test]
fn a_draft_can_show_that_the_handler_made_a_call() {
    let needs = r#"const {board}=s; if (board===undefined) throw new Error("Not connected.");"#;
    let post = r#"board.post({text:s.draft}); s.draft="";"#;
    let markup = format!("{DRAFT}<button onClick={{()=>connect(s)({{to:main}})}}>Switch</button>");
    for (body, stored) in [
        (format!("{needs} if (board.n>9) return; {post}"), false),
        (
            r#"if (s.board!==undefined) s.board.post({text:s.draft}); s.draft="";"#.into(),
            false,
        ),
        (
            format!(r#"{needs} const text=s.draft; s.draft=""; board.post({{text}});"#),
            false,
        ),
        (
            format!(r#"{needs} if (s.marks.some(m=>m==="")) return; {post}"#),
            false,
        ),
        (
            format!("{needs} {post} if (s.saved>9) return; s.marks=[];"),
            false,
        ),
        // Each way through the handler makes a call.
        (
            format!(
                r#"{needs} if (s.draft==="") board.add({{by:1}}); else board.post({{text:s.draft}});
                s.draft="";"#
            ),
            false,
        ),
        (
            format!(
                r#"const {{board}}=s; if (board===undefined) return;
                if (s.draft==="") {{ board.add({{by:1}}); return; }} {post}"#
            ),
            false,
        ),
        // The same with a check of the board before each call.
        (
            r#"if (s.tab==="a") {
                    if (s.board===undefined) return;
                    s.board.post({text:s.draft}); s.draft=""; return;
                }
                if (s.board===undefined) return;
                s.board.add({by:1});"#
                .into(),
            false,
        ),
        (
            r#"if (s.tab==="a") {
                    if (s.board===undefined) return;
                    s.board.post({text:s.draft}); s.draft="";
                } else { if (s.board===undefined) return; s.board.add({by:1}); }"#
                .into(),
            false,
        ),
        // Two turns of a loop make the same call.
        (
            r#"for (const mark of s.marks) {
                    if (s.board===undefined) return;
                    if (mark==="") { s.board.post({text:s.draft}); s.draft=""; return; }
                }"#
            .into(),
            false,
        ),
        // The call is the same for either number, and the draft is not.
        (
            format!(
                r#"{needs} if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; return; }}
                board.post({{text:"x"}}); s.draft="open";"#
            ),
            true,
        ),
        (
            format!(
                r#"{needs} if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; }}
                else board.post({{text:"x"}});"#
            ),
            true,
        ),
        (
            format!(
                r#"{needs} if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; }}
                if (board.n<=9) board.post({{text:"x"}});"#
            ),
            true,
        ),
        (
            format!(
                r#"{needs} if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; }}
                else {{
                    const to=s.tab==="a"?s.board:s.other;
                    if (to!==undefined) to.post({{text:"x"}});
                }}"#
            ),
            true,
        ),
        (
            format!(
                r#"{needs} const say=(text:string)=>{{board.post({{text}});}};
                if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; }} else say("x");"#
            ),
            true,
        ),
        // The other input can name the same board.
        (
            format!(
                r#"{needs} if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; }}
                else s.main.post({{text:"x"}});"#
            ),
            true,
        ),
        // The draft shows in which turn of the loop the call was made.
        (
            format!(
                r#"{needs} for (const n of [1,2,3])
                    if (board.n===n) {{ board.post({{text:"x"}}); s.draft=`${{n}}`; }}"#
            ),
            true,
        ),
        (
            format!(
                r#"{needs} let sent=false;
                for (const n of [1,2]) {{
                    if (n===1) {{
                        if (board.n>9) {{ board.post({{text:"x"}}); s.draft="full"; sent=true; }}
                    }} else if (!sent) board.post({{text:"x"}});
                }}"#
            ),
            true,
        ),
        // The exports decide more than whether the handler makes the call.
        (
            format!(
                r#"{needs} if (board.n>9) s.draft="full"; else s.draft="open";
                board.post({{text:"x"}});"#
            ),
            true,
        ),
        (
            format!(r#"{needs} if (board.n>9) s.draft="full"; board.post({{text:"x"}});"#),
            true,
        ),
        (
            format!(r#"{needs} board.post({{text:s.draft}}); if (board.n>9) return; s.draft="";"#),
            true,
        ),
        // Nothing is called when the draft gets this text.
        (
            format!(
                r#"const {{board}}=s; if (board===undefined) {{ s.draft="none"; return; }} {post}"#
            ),
            true,
        ),
        (format!("{needs} if (s.saved>9) return; {post}"), true),
    ] {
        let send = format!("const send = handler<void,State>((_,s)=>{{{body}}});");
        let handlers = format!("{EDIT}{send}{CONNECT}");
        assert_eq!(draft(&handlers, &markup), stored, "{body}");
    }
}

/// A call to one instance says nothing about the exports of another one.
#[test]
fn a_draft_can_tell_what_decided_the_call_of_another_instance() {
    let send = r#"const send = handler<void,State>((_,s)=>{
        s.main.post({text:s.draft}); s.draft="";
    });
    const pick = handler<{to:Board},State>(({to},s)=>{s.main=to;});"#;
    let tag = r#"const tag = handler<void,State>((_,s)=>{
        if (s.other===undefined) throw new Error("Not connected.");
        if (s.main.n>9) return;
        s.other.post({text:"x"}); s.draft="full";
    });"#;
    let markup = format!(
        "{DRAFT}<button onClick={{tag(s)}}>Tag</button>
        {{other!==undefined && <button onClick={{()=>pick(s)({{to:other}})}}>Pick</button>}}"
    );
    let view = View::new(&format!("{EDIT}{send}{tag}"), &markup);
    let send = HandlerId(view.lock.handlers.active["entry#send"]);
    let page = page(&view.plan, &view.inputs, send);
    assert!(page.session.contains(&view.field("draft")));
}

/// Which instance a view named before is data of its space.
#[test]
fn a_draft_can_tell_whether_the_view_named_an_instance_before() {
    for body in [
        r#"s.draft=s.board===undefined?"none":"some";"#,
        r#"if (s.board!==undefined) s.draft="some";"#,
    ] {
        let mark = format!("const mark = handler<void,State>((_,s)=>{{{body}}});");
        let markup = format!("{DRAFT}<button onClick={{mark(s)}}>Mark</button>");
        let handlers = format!("{EDIT}{SEND}{mark}");
        assert!(!draft(&handlers, &markup), "the view has one board");
        let switch = "<button onClick={()=>connect(s)({to:main})}>Switch</button>";
        let markup = format!("{markup}{switch}");
        assert!(draft(&format!("{handlers}{CONNECT}"), &markup), "{body}");
    }
}

#[test]
fn a_handler_that_clears_drafts_puts_nothing_into_them() {
    let clear = r#"s.draft=""; s.pick=undefined; s.marks=[];"#;
    let throws = r#"if (s.board===undefined) throw new Error("Not connected.");"#;
    for body in [
        format!("if (s.board===undefined) return; s.board.post({{text:s.draft}}); {clear}"),
        format!("if (s.board!==undefined) {{ s.board.post({{text:s.draft}}); {clear} }}"),
        format!("{throws} s.board.post({{text:s.draft}}); {clear}"),
        // The argument and another field do not decide what a draft gets.
        format!("{throws} s.board.post({{text:`${{s.draft}}${{s.saved}}`}}); {clear}"),
        format!("{throws} s.board.post({{text:s.draft}}); {clear} s.tab=s.tab+\"1\";"),
        format!(r#"{throws} s.board.post({{text:s.marks.map(m=>m.trim()).join(" ")}}); {clear}"#),
    ] {
        let send = format!("const send = handler<void,State>((_,s)=>{{{body}}});");
        let markup =
            format!("{DRAFT}<button onClick={{()=>connect(s)({{to:main}})}}>Switch</button>");
        let view = View::new(&format!("{EDIT}{send}{CONNECT}"), &markup);
        assert_eq!(view.page(), Page::default(), "{body}");
    }
    // The array is empty only until something is put into it.
    let add = "const add = handler<void,State>((_,s)=>{
        const marks:string[]=[]; marks.push(s.note); s.marks=marks;
    });";
    let markup = format!("{DRAFT}<button onClick={{add(s)}}>Add</button>");
    let view = View::new(&format!("{EDIT}{SEND}{add}"), &markup);
    assert_eq!(view.page().session, [view.field("marks")].into());
}

/// The instance around this one decides what such an input holds.
#[test]
fn an_input_from_outside_can_name_another_instance_later() {
    let start = r#"const start = handler<void,State>((_,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.draft=s.board.title;
    });"#;
    let markup = format!("{DRAFT}<button onClick={{start(s)}}>Edit</button>");
    let mut view = View::new(&format!("{EDIT}{SEND}{start}"), &markup);
    let draft = view.field("draft");
    assert!(!view.page().session.contains(&draft));
    let board = view.input("board");
    view.inputs.places.remove(&board);
    view.inputs.bound.insert(board);
    assert!(view.page().session.contains(&draft));
}

#[test]
fn a_draft_that_other_instances_can_write_is_not_supplied() {
    let send = r#"const send = handler<void,State>((_,s)=>{
        if (s.board===undefined) throw new Error("Not connected.");
        s.board.post({text:s.pad.get()});
    });"#;
    let markup = "<button onClick={send(s)}>Send</button>";
    for (exports, stored) in [("", false), ("pad:s.pad,", true)] {
        let view = View::exporting(send, "", exports, markup);
        let session = view.page().session;
        assert_eq!(session.contains(&view.field("pad")), stored, "{exports}");
    }
}

#[test]
fn a_draft_does_not_hide_which_references_are_stored() {
    let mark = r#"const mark = handler<void,State>((_,s)=>{
        s.draft=s.other===undefined?"":"set";
    });"#;
    let markup = format!("{DRAFT}<button onClick={{mark(s)}}>Mark</button>");
    assert!(draft(&format!("{EDIT}{SEND}{mark}"), &markup));
}

/// The nested component decides itself what it sends to the verb.
#[test]
fn a_verb_that_a_nested_component_receives_can_get_stored_data() {
    let child = r#"const Child = pattern((s:PatternState<{size:number;act:Verb<{by:number}>}>)=>({
        [UI]:<button onClick={()=>s.act({by:s.size})}>Go</button>
    }));"#;
    let markup = "<Child size={s.saved} act={pass(s)}/>";
    assert!(argument(&format!("{PASS}{child}"), markup));
}

#[test]
fn a_nested_component_does_not_change_what_the_view_sends() {
    let child = "const Child = pattern((s:PatternState<{size:number}>)=>({[UI]:<p>{s.size}</p>}));";
    let markup = "<Child size={s.saved}/>
        {board!==undefined && <button onClick={()=>board.add({by:1})}>Go</button>}";
    assert!(!argument(child, markup));
    let markup = format!("<Child size={{s.saved}}/>{DRAFT}");
    assert!(!draft(&format!("{EDIT}{SEND}{child}"), &markup));
}

/// The created instance decides itself what it sends to the verb.
#[test]
fn a_verb_that_a_created_instance_receives_can_get_stored_data() {
    let markup = "<button onClick={()=>pass(s)({by:1})}>Add</button>";
    let mut view = View::new(PASS, markup);
    assert!(!view.page().argument);
    let handler = caller(&view.plan);
    let input = InputId(0);
    let capture = VerbCapture { handler, input };
    let created = view.plan.interface.verb_captures.entry(SubPlanUseId(0));
    created.or_default().insert(input, capture);
    assert!(view.page().argument);
}

#[test]
fn an_event_without_a_value_sends_nothing() {
    for control in [
        "<button onClick={add(s)}>{s.note}</button>",
        "<cf-vscroll snapToBottom oncf-scroll={add(s)}><p>{s.note}</p></cf-vscroll>",
        "<cf-input value={s.note} oncf-focus={add(s)}/>",
    ] {
        assert!(!argument(ADD, control), "{control}");
    }
}

#[test]
fn a_draft_stays_typed_in_a_view_with_tabs() {
    let choose = "const choose = handler<{value:string},State>(({value},s)=>{s.tab=value;});";
    let markup = format!(
        r#"<cf-tabs value={{s.tab}} oncf-change={{choose(s)}}>
            <cf-tab-list><cf-tab value="a">A</cf-tab><cf-tab value="b">B</cf-tab></cf-tab-list>
        </cf-tabs>{DRAFT}"#
    );
    assert!(!draft(&format!("{EDIT}{SEND}{choose}"), &markup));
}

/// A link that the view shows can put stored data into its own address.
#[test]
fn a_draft_from_the_address_of_the_page_is_not_supplied() {
    let markup = r#"<cf-url-param name="note" value={s.draft} oncf-change={edit(s)}/>
        <button onClick={send(s)}>Send</button>"#;
    assert!(draft(&format!("{EDIT}{SEND}"), markup));
}

/// Whoever creates an instance chooses the values of its inputs.
#[test]
fn a_draft_that_the_instance_was_created_with_is_not_supplied() {
    let mut view = View::new(&format!("{EDIT}{SEND}"), DRAFT);
    for (name, stored) in [("saved", vec![]), ("draft", vec![view.field("draft")])] {
        view.inputs.bound = [view.input(name)].into();
        assert_eq!(view.page().session, stored.into_iter().collect(), "{name}");
    }
}
