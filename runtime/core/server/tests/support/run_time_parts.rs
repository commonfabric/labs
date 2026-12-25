//! A page that shows a part of another program, which it got through a verb.

use super::{
    instance_bindings::{instance, open_view, save_with},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::{PlanLock, lock::Namespace};

/// Gives its first item to each part that it was sent.
const PAGE: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type State = {items:Default<Item[],[{text:"open",hidden:"secret"},{text:"second",hidden:"other"}]>;kinds:Default<{kind:Kind}[],[]>};
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), items:s.items,
    [UI]:<main><h1>page</h1>{s.kinds.map(row=><row.kind item={s.items.at(0)}/>)}</main>
}));
export default Page;
"#;

/// Sends the page a part.
const SENDER: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
type Given = {item?:Item};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
export const Part = pattern((s:PatternState<{item?:Item}>)=>({[UI]:<p><b>part</b>{s.item?.text ?? "none"}</p>}));
type State = {items:Default<Item[],[]>;page:InstanceRef<{add:Verb<{kind:Kind}>}>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s),items:s.items}));
export default Page;
"#;

/// TEMPORARY: prints what a part shows whose author chose the page's numbers.
#[tokio::test]
async fn a_part_of_another_program_shows_no_other_field_of_the_page() {
    let cases = [
        ("own numbers", None),
        ("same numbers", Some(false)),
        ("crossed", Some(true)),
    ];
    for (n, (name, crossed)) in cases.into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 60 + n as u8).await;
        let (mut owner, space) = setup(&server).await;
        let lock = |n: u8| PlanLock::new(hex::encode([n; 32])).unwrap();
        let page = save_with(&mut owner, space, PAGE, 20, lock(120)).await;
        let mut chosen = lock(121);
        if let Some(crossed) = crossed {
            let number = page.relations.active["entry#Page.items"];
            let fields = &page.fields[&number].active;
            let (mut text, mut hidden) = (fields["text"], fields["hidden"]);
            if crossed {
                std::mem::swap(&mut text, &mut hidden);
            }
            chosen
                .relations
                .active
                .insert("entry#Page.items".into(), number);
            let active = [("text".into(), text), ("hidden".into(), hidden)].into();
            let names = Namespace {
                active,
                retired: vec![],
            };
            chosen.fields.insert(number, names);
        }
        let sender = save_with(&mut owner, space, SENDER, 21, chosen).await;
        eprintln!(
            "TRIAL {name}: {:?} {:?}",
            page.relations.active, sender.relations.active
        );
        let app = instance(&mut owner, space, &page, 22, &[]).await;
        let bound = [("page", Value::Ref(app.1))];
        let other = instance(&mut owner, space, &sender, 23, &bound).await;
        call(&mut owner, other, "send", 24, vec![]).await;
        let (_, render) = Tab::open(&server, name, app, &page).await;
        let texts = [
            "page", "part", "open", "secret", "second", "other", "none", "end",
        ];
        let counts = texts.map(|text| (text, times(&render, text)));
        eprintln!("TRIAL {name}: {counts:?}");
    }
}

/// Adds two rows with the texts of its owner, and gives its first one to parts.
const FILLED: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default,type Confidential} from "@commonfabric/pattern-language";
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
interface Item {text:TEXT;hidden:HIDDEN}
type Unused = Confidential<string,Mine>;
type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type State = {items:Default<Item[],[]>;kinds:Default<{kind:Kind}[],[]>};
const fill = handler<void,State>((_,s)=>{s.items.push({text:"open",hidden:"secret"});s.items.push({text:"second",hidden:"other"});});
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), fill:fill(s),
    [UI]:<main><h1>page</h1>{s.kinds.map(row=><row.kind item={s.items.at(0)}/>)}</main>
}));
export default Page;
"#;

/// TEMPORARY: prints what two people get from a part with chosen numbers.
#[tokio::test]
async fn a_part_with_chosen_numbers_keeps_private_values_private() {
    const MINE: &str = "Confidential<string,Mine>";
    const MINE_TYPE: &str = r#"type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Unused = Confidential<string,Mine>;"#;
    let own = "item?:Item;mine:Default<{text:string;hidden:string}[],[]>";
    let given = r#"{s.item?.text ?? "none"}{s.item?.hidden}"#;
    let one = r#"{s.item?.text ?? "none"}"#;
    let texts = "{s.mine.map(i=><i>{i.text}</i>)}";
    let list = "{s.mine.map(i=><i>{i.text}{i.hidden}</i>)}";
    let pages = [
        ("public", "string", "string"),
        ("hidden private", "string", MINE),
        ("both private", MINE, MINE),
    ];
    let parts = [
        ("given", "item?:Item", given, "entry#Page.items", false),
        (
            "given crossed",
            "item?:Item",
            given,
            "entry#Page.items",
            true,
        ),
        (
            "given crossed, text only",
            "item?:Item",
            one,
            "entry#Page.items",
            true,
        ),
        (
            "list crossed, text only",
            own,
            texts,
            "entry#Part.mine",
            true,
        ),
        ("list", own, list, "entry#Part.mine", false),
        ("list crossed", own, list, "entry#Part.mine", true),
        (
            "CONTROL, no part",
            "item?:Item",
            given,
            "entry#Page.items",
            false,
        ),
    ];
    for (p, (policy, text, hidden)) in pages.into_iter().enumerate() {
        for (q, (name, inputs, shown, relation, crossed)) in parts.into_iter().enumerate() {
            let case = format!("{policy}, {name}");
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
            let server = Server::start(dir.path(), 70 + (7 * p + q) as u8).await;
            let (mut owner, space) = setup(&server).await;
            let reader = SpaceVerb::Grant(person(2), Role::Reader);
            commit(&mut owner, space, 9, reader).await;
            let lock = |n: u8| PlanLock::new(hex::encode([n; 32])).unwrap();
            let source = FILLED.replace("TEXT", text).replace("HIDDEN", hidden);
            let source = source.replace("OWNER", &did(&id(1)));
            let source = if name.starts_with("CONTROL") {
                let shown = "{s.items.map(i=><i>{i.text}{i.hidden}</i>)}";
                source.replace("<h1>page</h1>", &format!("<h1>page</h1>{shown}"))
            } else {
                source
            };
            let page = save_with(&mut owner, space, &source, 20, lock(120)).await;
            let mut chosen = lock(121);
            let number = page.relations.active["entry#Page.items"];
            let fields = &page.fields[&number].active;
            let (mut first, mut last) = (fields["text"], fields["hidden"]);
            if crossed {
                std::mem::swap(&mut first, &mut last);
            }
            chosen.relations.active.insert(relation.into(), number);
            let active = [("text".into(), first), ("hidden".into(), last)].into();
            let retired = vec![];
            chosen.fields.insert(number, Namespace { active, retired });
            let source = SENDER
                .replace("type Default}", "type Default,type Confidential}")
                .replace(
                    "interface Item {text:string;hidden:string}",
                    &format!("{MINE_TYPE}\ninterface Item {{text:{text};hidden:{hidden}}}"),
                )
                .replace("item?:Item}>)", &format!("{inputs}}}>)"))
                .replace(r#"{s.item?.text ?? "none"}"#, shown);
            let source = source.replace("OWNER", &did(&id(1)));
            assert!(source.contains(shown) && source.contains(inputs));
            let sender = save_with(&mut owner, space, &source, 21, chosen).await;
            assert_eq!(sender.relations.active[relation], number);
            let app = instance(&mut owner, space, &page, 22, &[]).await;
            call(&mut owner, app, "fill", 25, vec![]).await;
            let bound = [("page", Value::Ref(app.1))];
            let other = instance(&mut owner, space, &sender, 23, &bound).await;
            let sending = std::panic::AssertUnwindSafe(call(&mut owner, other, "send", 24, vec![]));
            if futures_util::FutureExt::catch_unwind(sending)
                .await
                .is_err()
            {
                eprintln!("PRIVATE {case} | the page refused the part");
                continue;
            }
            for signer in [1, 2] {
                let url = format!("ws://{}/ws", server.addr);
                let mut socket = socket::authenticate_url(url.clone(), signer).await;
                let view = page.views.active["entry#Page.[UI]"];
                let sent = open_view(&mut socket, subscription(app.0, app.1, view)).await;
                if let ServerMessage::Refusal(refusal) = &sent {
                    eprintln!("PRIVATE {case} | person {signer} | {:?}", refusal.reason);
                    continue;
                }
                let sent = sent.encode().unwrap();
                let socket = socket::authenticate_url(url, signer).await;
                let (_, render) = Tab::show(socket, &case, app, &page).await;
                let texts = ["page", "part", "open", "secret", "second", "other", "none"];
                let painted = texts.map(|text| times(&render, text));
                let sent = texts.map(|text| {
                    let parts = sent.windows(text.len());
                    parts.filter(|part| *part == text.as_bytes()).count() + times(&sent, text)
                });
                eprintln!("PRIVATE {case} | person {signer} | painted {painted:?} | sent {sent:?}");
            }
        }
    }
}

/// Shows its first item to parts, and takes the text of a row that they send.
const PICKING: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
interface Other {text:string;hidden:string}
type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type State = {items:Default<Item[],[{text:"open",hidden:"secret"},{text:"second",hidden:"other"}]>;others:Default<Other[],[{text:"foreign",hidden:"strange"}]>;kinds:Default<{kind:Kind}[],[]>;picked:Default<string,"nothing">};
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
const pick = handler<{item:Item},State>(({item},s)=>{s.picked=item.text;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), pick:pick(s), items:s.items, others:s.others, picked:s.picked,
    [UI]:<main><h1>page</h1>{s.kinds.map(row=><row.kind item={s.items.at(0)}/>)}</main>
}));
export default Page;
"#;

/// Sends the page a part with a button, which gives the row back to the page.
const CHOOSING: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}

type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type Board = InstanceRef<{add:Verb<{kind:Kind}>;pick:Verb<{item:Item}>}>;
type Inner = {item?:Item;page:Board};
const choose = handler<void,Inner>((e,s)=>{if(s.item!==undefined){s.page.pick({item:s.item});}});
export const Part = pattern((s:PatternState<Inner>)=>({[UI]:<p><b>part</b>{s.item?.text ?? "none"}<button onClick={choose(s)}>choose</button></p>}));
type State = {page:Board;items:Default<Item[],[]>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({page:s.page})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s),items:s.items}));
export default Page;
"#;

/// The same button in a part of that part.
const CHOOSING_INSIDE: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}

type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type Board = InstanceRef<{add:Verb<{kind:Kind}>;pick:Verb<{item:Item}>}>;
type Inner = {item?:Item;page:Board};
const choose = handler<void,Inner>((e,s)=>{if(s.item!==undefined){s.page.pick({item:s.item});}});
const Deep = pattern((s:PatternState<Inner>)=>({[UI]:<p><b>part</b>{s.item?.text ?? "none"}<button onClick={choose(s)}>choose</button></p>}));
export const Part = pattern((s:PatternState<Inner>)=>({[UI]:<section><Deep item={s.item} page={s.page}/></section>}));
type State = {page:Board;items:Default<Item[],[]>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({page:s.page})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s),items:s.items}));
export default Page;
"#;

/// TEMPORARY: prints which row a verb of the page gets from a press in a part.
#[tokio::test]
async fn a_verb_of_the_page_gets_the_row_that_a_part_was_given() {
    let numbers = [
        ("own numbers", None),
        ("same number", Some(("entry#Page.items", false))),
        ("crossed", Some(("entry#Page.items", true))),
        ("the other list", Some(("entry#Page.others", false))),
    ];
    let parts = [("part", CHOOSING), ("part in a part", CHOOSING_INSIDE)];
    for (p, (place, source)) in parts.into_iter().enumerate() {
        for (n, (name, number)) in numbers.into_iter().enumerate() {
            let case = format!("{place}, {name}");
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
            let server = Server::start(dir.path(), 110 + (4 * p + n) as u8).await;
            let (mut owner, space) = setup(&server).await;
            let lock = |n: u8| PlanLock::new(hex::encode([n; 32])).unwrap();
            let page = save_with(&mut owner, space, PICKING, 20, lock(120)).await;
            let mut chosen = lock(121);
            if let Some((relation, crossed)) = number {
                let number = page.relations.active[relation];
                let fields = &page.fields[&number].active;
                let (mut first, mut last) = (fields["text"], fields["hidden"]);
                if crossed {
                    std::mem::swap(&mut first, &mut last);
                }
                chosen
                    .relations
                    .active
                    .insert("entry#Page.items".into(), number);
                let active = [("text".into(), first), ("hidden".into(), last)].into();
                let retired = vec![];
                chosen.fields.insert(number, Namespace { active, retired });
            }
            let sender = save_with(&mut owner, space, source, 21, chosen).await;
            let app = instance(&mut owner, space, &page, 22, &[]).await;
            let bound = [("page", Value::Ref(app.1))];
            let other = instance(&mut owner, space, &sender, 23, &bound).await;
            call(&mut owner, other, "send", 24, vec![]).await;
            let (mut tab, render) = Tab::open(&server, &case, app, &page).await;
            let texts = ["part", "open", "secret", "none", "choose"];
            let painted = texts.map(|text| times(&render, text));
            eprintln!("PRESS {case} | painted {painted:?}");
            if painted[4] == 0 {
                continue;
            }
            let pressed = std::panic::AssertUnwindSafe(tab.click_part());
            let outcome = futures_util::FutureExt::catch_unwind(pressed).await;
            eprintln!("PRESS {case} | outcome {outcome:?}");
            let picked = page.views.active["entry#Page.picked"];
            let shown = open_view(&mut owner, subscription(app.0, app.1, picked)).await;
            let shown = shown.encode().unwrap();
            let rows = [
                "nothing", "open", "second", "secret", "other", "foreign", "strange",
            ];
            let found = rows.map(|text| {
                let parts = shown.windows(text.len());
                (
                    text,
                    parts.filter(|part| *part == text.as_bytes()).count() + times(&shown, text),
                )
            });
            eprintln!("PRESS {case} | picked {found:?}");
        }
    }
}
