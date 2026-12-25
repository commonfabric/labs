//! The policies of a part, which its own plan decides and not the plan of its
//! page.

use super::{
    instance_bindings::{address, instance, open_view, save_with},
    part_lookups::{Tab, call, paints, send},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// What the page and its parts share. The viewer writes `text`, so it has
/// their authorship and no other integrity.
const SHARED: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default,type Confidential,type RequiresIntegrity,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Given = {text:string;secret:string};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
type Private = Confidential<Default<string,"secret">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Subject = readonly [{kind:"represents-principal";subject:CurrentPrincipal}];
"#;

/// The handler `approve` certifies `one` and `two`. The others copy one field.
const COPIES: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type AddIntegrity,type RequiresIntegrity} from "@commonfabric/pattern-language";
type State = {
    zero:AddIntegrity<Default<number,0>,"approved">; zeroChecked:RequiresIntegrity<Default<number,0>,["approved"]>;
    one?:AddIntegrity<number,"approved">; oneChecked?:RequiresIntegrity<number,["approved"]>; onePlain?:number;
    two?:AddIntegrity<number|string,"approved">; twoChecked?:RequiresIntegrity<number|string,["approved"]>; twoPlain?:number|string;
};
const approve = handler<void,State>((_,s)=>{s.zero=1;s.one=1;s.two="two";s.onePlain=1;s.twoPlain="two";});
const copyNumber = handler<void,State>((_,s)=>{s.zeroChecked=s.zero;});
const approveNumber = handler<void,State>((_,s)=>{s.zero=2;s.zeroChecked=s.zero;});
const approveOptional = handler<void,State>((_,s)=>{s.one=2;s.oneChecked=s.one;});
const approveUnion = handler<void,State>((_,s)=>{s.two="new";s.twoChecked=s.two;});
const copyOptional = handler<void,State>((_,s)=>{s.oneChecked=s.one;});
const copyUnion = handler<void,State>((_,s)=>{s.twoChecked=s.two;});
const plainOptional = handler<void,State>((_,s)=>{s.oneChecked=s.onePlain;});
const plainUnion = handler<void,State>((_,s)=>{s.twoChecked=s.twoPlain;});
export default pattern((s:PatternState<State>)=>({approve:approve(s),copyNumber:copyNumber(s),approveNumber:approveNumber(s),approveOptional:approveOptional(s),approveUnion:approveUnion(s),copyOptional:copyOptional(s),copyUnion:copyUnion(s),plainOptional:plainOptional(s),plainUnion:plainUnion(s),[UI]:<p>Copies</p>}));
"#;

/// The field `checked` holds only what `approve` certified, or nothing.
const CHECKED: &str = r#"
import {pattern,handler,UI,type PatternState,type AddIntegrity,type RequiresIntegrity} from "@commonfabric/pattern-language";
type State = {given?:AddIntegrity<string,"approved">;checked?:RequiresIntegrity<string,["approved"]>};
const approve = handler<void,State>((_,s)=>{s.given="yes";});
const copy = handler<void,State>((_,s)=>{s.checked=s.given;});
export const Page = pattern((s:PatternState<State>)=>({approve:approve(s),copy:copy(s),[UI]:<p>{`checked ${s.checked ?? "nothing"}`}</p>}));
export default Page;
"#;

/// The handler `read` reads the field `note`, which the caller has to have written.
const OWN_NOTE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type RequiresIntegrity,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type State = {note?:RequiresIntegrity<AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof write>>,Author>;seen:Default<string,"">};
const write = handler<void,Pick<State,"note">>((_,s)=>{s.note="yes";});
const read = handler<void,State>((_,s)=>{s.seen=s.note ?? "nothing";});
export const Page = pattern((s:PatternState<State>)=>({write:write(s),read:read(s),[UI]:<p>{`seen ${s.seen}`}</p>}));
export default Page;
"#;

/// The page of `parts`, which also shows each part that another program adds.
fn page(parts: &str, added: &str) -> String {
    format!(
        r#"{SHARED}
const Mine = pattern((s:PatternState<{{text:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<p>{{`mine ${{s.text}}`}}</p>}}));
const Subjects = pattern((s:PatternState<{{text:RequiresIntegrity<string,Subject>}}>)=>({{[UI]:<p>{{`subject ${{s.text}}`}}</p>}}));
type State = {{
    text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"empty">,typeof write>>;
    secret:Private;
    note:RequiresIntegrity<Default<string,"">,Author>;
    kinds:Default<{{kind:Kind}}[],[]>;
}};
const write = handler<{{text:string}},Pick<State,"text">>(({{text}},s)=>{{s.text=text;}});
const add = handler<{{kind:Kind}},Pick<State,"kinds">>(({{kind}},s)=>{{s.kinds.push({{kind}});}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s), add:add(s),
    [UI]:<main><b>{{`page ${{s.text}}`}}</b>{parts}{added}</main>
}}));
export default Page;"#
    )
}

const ADDED: &str = "{s.kinds.map(row=><row.kind text={s.text} secret={s.secret}/>)}";

/// A program that adds its part to the page.
fn adder(input: &str, content: &str) -> String {
    format!(
        "{SHARED}
const Part = pattern((s:PatternState<{input}>)=>({{[UI]:<p>{content}</p>}}));
type State = {{page:InstanceRef<{{add:Verb<{{kind:Kind}}>}}>}};
const add = handler<{{name:string}},State>((_,s)=>{{s.page.add({{kind:Part.bind({{}})}});}});
export const Page = pattern((s:PatternState<State>)=>({{add:add(s)}}));
export default Page;"
    )
}

fn lineage(n: u8) -> PlanLock {
    PlanLock::new(hex::encode([100 + n; 32])).unwrap()
}

fn text(name: &'static str, value: &str) -> Vec<(&'static str, Argument)> {
    vec![(name, Argument::Text(value.into()))]
}

/// The author of a program chooses the numbers of its policies. The parts here
/// use the numbers that the page has for weaker ones.
#[tokio::test]
async fn a_part_of_another_program_keeps_its_own_policies() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = save_with(&mut owner, space, &page("", ADDED), 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "write", 3, text("text", "written")).await;

    let requires = |policy| format!("{{text:RequiresIntegrity<string,{policy}>;secret:string}}");
    let public = |content| {
        format!(
            "<cf-cfc-render-boundary maxConfidentiality={{[]}}>{content}</cf-cfc-render-boundary>"
        )
    };
    let requirement = ("entry#Part.text:requirement", "entry#Page.note:requirement");
    let ceiling = ("render:public", "entry#Page.secret:floor");
    let parts = [
        (requires("Author"), "{`author ${s.text}`}".into(), None),
        (
            requires("Subject"),
            "{`subject ${s.text}`}".into(),
            Some(requirement),
        ),
        ("Given".into(), public("{`open ${s.text}`}"), None),
        (
            "Given".into(),
            public("{`closed ${s.secret}`}"),
            Some(ceiling),
        ),
    ];
    for (n, (input, content, number)) in parts.iter().enumerate() {
        let n = 10 * (n as u8 + 1);
        let mut chosen = lineage(n);
        if let Some((own, pages)) = *number {
            let number = lock.policies.active[pages];
            chosen.policies.active.insert(own.into(), number);
        }
        let saved = save_with(&mut owner, space, &adder(input, content), n, chosen).await;
        if let Some((own, pages)) = *number {
            assert_eq!(saved.policies.active[own], lock.policies.active[pages]);
        }
        let bound = [("page", address(&server, app))];
        let adder = instance(&mut owner, space, &saved, n + 1, &bound).await;
        call(&mut owner, adder, "add", n + 2, text("name", "part")).await;
    }

    let url = format!("ws://{}/ws", server.addr);
    let mut socket = socket::authenticate_url(url, 1).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let sent = open_view(&mut socket, subscription(app.0, app.1, view)).await;
    let sent = sent.encode().unwrap();
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    for (route, bytes) in [("sent", sent), ("shown", shown)] {
        let texts = [
            "page written",
            "author written",
            "subject written",
            "open written",
            "closed secret",
        ];
        assert_eq!(
            texts.map(|text| paints(&bytes, text)),
            [true, true, false, true, false],
            "{route}"
        );
    }
}

/// The browser composes the parts of the first page, and the server those of the
/// second. A page that shows either one leaves out the same part of it.
#[tokio::test]
async fn an_unmet_requirement_empties_only_its_part() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let outer = format!(
        r#"{SHARED}
type State = {{item:InstanceRef<{{[UI]:JSX.Element}}>}};
export const Page = pattern((s:PatternState<State>)=>({{[UI]:<main><i>Around</i>{{s.item}}</main>}}));"#
    );
    for (n, added) in [(1, ""), (11, ADDED)] {
        let source = page("<Mine text={s.text}/><Subjects text={s.text}/>", added);
        let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call(&mut owner, app, "write", n + 2, text("text", "written")).await;
        let around = save_with(&mut owner, space, &outer, n + 3, lineage(n + 3)).await;
        let bound = [("item", address(&server, app))];
        let shows = instance(&mut owner, space, &around, n + 4, &bound).await;
        for (app, lock, outside) in [(app, &lock, false), (shows, &around, true)] {
            let (_, shown) = Tab::open(&server, "Page", app, lock).await;
            let texts = ["Around", "page written", "mine written", "subject written"];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [outside, true, true, false],
                "{added}"
            );
        }
    }
}

/// Parts whose inputs are optional or a union, and require the author of the
/// text. The viewer writes `text`, `shape` and `lines`.
const WRAPPED: &str = r#"
type Shape = {kind:"named";name:string}|{kind:"counted";n:number};
const Plain = pattern((s:PatternState<{text?:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`plain ${s.text ?? "nothing"}`}</p>}));
const Chosen = pattern((s:PatternState<{text?:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`chosen ${s.text ?? "nothing"}`}</p>}));
const Present = pattern((s:PatternState<{text?:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`present ${s.text ?? "nothing"}`}</p>}));
const Changed = pattern((s:PatternState<{text?:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`changed ${s.text ?? "nothing"}`}</p>}));
const Absent = pattern((s:PatternState<{text?:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`absent ${s.text ?? "nothing"}`}</p>}));
const Computed = pattern((s:PatternState<{lines?:RequiresIntegrity<string[],Author>}>)=>({[UI]:<p>{`computed ${s.lines===undefined ? "nothing" : s.lines.length}`}</p>}));
const Union = pattern((s:PatternState<{shape:RequiresIntegrity<Shape,Author>}>)=>({[UI]:<p>{s.shape.kind==="named" ? `union ${s.shape.name}` : "counted"}</p>}));
const Lines = pattern((s:PatternState<{lines?:RequiresIntegrity<string[],Author>}>)=>({[UI]:<p>{`lines ${s.lines===undefined ? "nothing" : s.lines.join(" ")}`}</p>}));
type State = {
    text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"empty">,typeof write>>;
    shape?:AuthoredByCurrentUser<WriteAuthorizedBy<Shape,typeof write>>;
    lines:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string[],[]>,typeof write>>;
    flag:Default<boolean,true>;
    secret:Private;
    kinds:Default<{kind:Kind}[],[]>;
};
const write = handler<{text:string},Pick<State,"text"|"shape"|"lines">>(({text},s)=>{s.text=text;s.shape={kind:"named",name:text};s.lines=[text];});
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s),
    [UI]:<main>
        <Plain text={s.text}/>
        <Chosen text={s.flag ? s.text : "other"}/>
        <Present text={s.flag ? s.text : undefined}/>
        <Changed text={s.flag ? `${s.text}!` : undefined}/>
        <Absent text={s.flag ? undefined : s.text}/>
        <Lines lines={s.flag ? s.lines : undefined}/>
        <Computed lines={s.flag ? [] : s.lines}/>
        {s.shape===undefined ? null : <Union shape={s.shape}/>}
        {s.kinds.map(row=><row.kind text={s.text} secret={s.secret}/>)}
    </main>
}));
export default Page;
"#;

/// The browser composes the parts of the first page, and the server those of the
/// second.
#[tokio::test]
async fn a_part_shows_an_optional_value_or_a_union_that_has_its_required_author() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let added = "{s.kinds.map(row=><row.kind text={s.text} secret={s.secret}/>)}";
    assert!(WRAPPED.contains(added));
    for (n, source) in [(1, WRAPPED.replace(added, "")), (11, WRAPPED.into())] {
        let source = format!("{SHARED}{source}");
        let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call(&mut owner, app, "write", n + 2, text("text", "written")).await;
        let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
        let texts = [
            "plain written",
            "chosen written",
            "present written",
            "lines written",
            "union written",
            "absent nothing",
        ];
        assert_eq!(texts.map(|text| paints(&shown, text)), [true; 6], "{n}");
        // No one wrote the changed text or the empty list. Both are values, so
        // the part does not take them for absent ones.
        let others = ["changed", "computed"];
        assert_eq!(others.map(|text| paints(&shown, text)), [false; 2], "{n}");
    }
}

/// A field of the page itself, before it has a value and with one.
#[tokio::test]
async fn a_stored_field_without_a_value_needs_no_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = save_with(&mut owner, space, CHECKED, 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "checked nothing"));
    for (n, verb) in [(3, "approve"), (4, "copy")] {
        assert_eq!(send(&mut owner, app, verb, n, vec![]).await, None, "{verb}");
    }
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "checked yes"));
}

/// An empty field has nothing unproven in it, so a handler that reads it runs. The
/// value that somebody else wrote refuses the event.
#[tokio::test]
async fn a_handler_reads_an_empty_field_and_no_value_without_its_required_author() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    commit(
        &mut owner,
        space,
        9,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let lock = save_with(&mut owner, space, OWN_NOTE, 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let url = format!("ws://{}/ws", server.addr);
    let mut other = socket::authenticate_url(url, 2).await;
    assert_eq!(send(&mut other, app, "read", 3, vec![]).await, None);
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "seen nothing"));

    assert_eq!(send(&mut owner, app, "write", 4, vec![]).await, None);
    let refusal = send(&mut other, app, "read", 5, vec![]).await;
    assert!(refusal.is_some());
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "seen nothing"));
    assert_eq!(send(&mut owner, app, "read", 6, vec![]).await, None);
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "seen yes"));
}

/// A copy of a whole field keeps its certificate, also if the field is optional
/// or has one of several types.
#[tokio::test]
async fn a_copy_of_an_optional_value_or_a_union_keeps_its_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = save_with(&mut owner, space, COPIES, 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    for (n, verb, refused) in [
        (3, "approve", false),
        (4, "copyOptional", false),
        (5, "copyUnion", false),
        (8, "copyNumber", false),
        (6, "plainOptional", true),
        (7, "plainUnion", true),
    ] {
        let refusal = send(&mut owner, app, verb, n, vec![]).await;
        assert_eq!(refusal.is_some(), refused, "{verb}: {refusal:?}");
    }
    // A handler that reads what it has just written gets the same answer for
    // each kind of field.
    let mut answers = vec![];
    for (n, verb) in [
        (9, "approveNumber"),
        (10, "approveOptional"),
        (11, "approveUnion"),
    ] {
        answers.push(send(&mut owner, app, verb, n, vec![]).await);
    }
    assert_eq!(answers[1], answers[0], "{answers:?}");
    assert_eq!(answers[2], answers[0], "{answers:?}");
}
