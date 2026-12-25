//! A page that leaves out optional inputs of its parts.

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::{Tab, call, outcome, times},
    *,
};

/// Applies each part that it was sent without its input, and again with it. It
/// does the same with parts that it names.
const PAGE: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default,type Wish,type InstanceRef} from "@commonfabric/pattern-language";
type Given = {text?:string;item?:InstanceRef<{title:string}>};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
type State = {kinds:Default<{kind:Kind}[],[]>};
const Named = pattern((s:PatternState<Given>)=>({[UI]:<p><b>named</b>{s.text ?? "unset"}<i>{s.item?.title ?? "vacant"}</i></p>}));
const Filled = pattern((s:PatternState<Given>)=>({[UI]:<p><b>named</b>{s.text ?? "unset"}<i>{s.item?.title ?? "vacant"}</i></p>}));
const Listed = pattern((s:PatternState<Given>)=>({[UI]:<em>{s.text ?? "listed"}</em>}));
const Title = pattern((s:PatternState<{title?:Wish<string,"home","title">}>)=>({[UI]:<i>{s.title ?? "no title"}</i>}));
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main><h1>page</h1><Named/><Filled text="set" item={undefined}/>{s.kinds.map(row=>{const Bare=row.kind;const Given=row.kind;return <section><Listed/><Bare/><Given text="given" item={undefined}/></section>;})}</main>
}));
export default Page;
"#;

/// Another program, which sends the page a part. `GIVEN` declares the input of
/// the part. The part has another optional input, which the page's type does not
/// name.
const SENDER: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type Given = {GIVEN;item?:InstanceRef<{title:string}>};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
type Own = {GIVEN;item?:InstanceRef<{title:string}>;more?:string};
export const Part = pattern((s:PatternState<Own>)=>({[UI]:<p><b>part</b>{s.text ?? "none"}<i>{s.item?.title ?? "nothing"}</i><em>{s.more ?? "unnamed"}</em></p>}));
type State = {page:InstanceRef<{add:Verb<{kind:Kind}>}>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s)}));
export default Page;
"#;

#[tokio::test]
async fn a_part_is_shown_without_an_optional_input() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = SENDER.replace("GIVEN", "text?:string");
    let sender = pattern(&mut owner, space, &source, 20).await;
    // A part of the second page looks something up.
    let mut pages = vec![];
    for (n, title) in [(30, ""), (40, "<Title/>")] {
        let source = PAGE.replace("<h1>page</h1>", &format!("<h1>page</h1>{title}"));
        let page = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        let bound = [("page", Value::Ref(app.1))];
        let other = instance(&mut owner, space, &sender, n + 2, &bound).await;
        call(&mut owner, other, "send", n + 3, vec![]).await;
        pages.push((title, app, page));
    }
    for (title, app, page) in pages {
        let (_, render) = Tab::open(&server, "Page", app, &page).await;
        let texts = [
            "named", "unset", "set", "vacant", "part", "none", "given", "nothing", "listed",
            "unnamed",
        ];
        let shown = texts.map(|text| times(&render, text));
        // "unset" contains "set". The two uses of the part that was sent have one
        // template, which holds "part", and "unnamed" contains "named".
        assert_eq!(shown, [4, 1, 2, 2, 1, 1, 1, 2, 1, 2], "{title:?}");
        assert_eq!(times(&render, "no title"), usize::from(!title.is_empty()));
    }
}

/// The page's type for a part has an optional text. A program whose type has a
/// required one cannot send its part there.
#[tokio::test]
async fn a_program_cannot_send_a_part_that_requires_an_optional_input() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 98).await;
    let (mut owner, space) = setup(&server).await;
    let page = pattern(&mut owner, space, PAGE, 20).await;
    let app = instance(&mut owner, space, &page, 22, &[]).await;
    for (n, given, fits) in [(30, "text:string", false), (40, "text?:string", true)] {
        let source = SENDER.replace("GIVEN", given);
        let sender = pattern(&mut owner, space, &source, n).await;
        let bound = [("page", Value::Ref(app.1))];
        let sender = instance(&mut owner, space, &sender, n + 1, &bound).await;
        let sent = outcome(&mut owner, sender, "send", n + 2, vec![]).await;
        let committed = matches!(sent, Outcome::Committed { .. });
        assert_eq!(committed, fits, "{given}: {sent:?}");
        let (_, render) = Tab::open(&server, "Page", app, &page).await;
        let shown = ["vacant", "part"].map(|text| times(&render, text));
        assert_eq!(shown, [2, fits.into()], "{given}");
    }
}

/// Sends a part that hands its input on to a part of its own. A handler of the
/// inner part reads the input.
const NESTING: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default} from "@commonfabric/pattern-language";
type Given = {text?:string;item?:InstanceRef<{title:string}>};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
type Own = {text?:string;seen:Default<string,"unseen">};
const see = handler<void,Own>((_,s)=>{s.seen=s.text ?? "nothing";});
const Inner = pattern((s:PatternState<Own>)=>({[UI]:<p><b>inner</b>{s.text ?? "none"}<i>{s.seen}</i><button onClick={see(s)}>see</button></p>}));
export const Part = pattern((s:PatternState<Given>)=>({[UI]:<section><b>outer</b><Inner text={s.text}/></section>}));
type State = {page:InstanceRef<{add:Verb<{kind:Kind}>}>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s)}));
export default Page;
"#;

/// The page shows the part without its input and again with it.
#[tokio::test]
async fn a_part_hands_on_an_input_that_its_page_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 97).await;
    let (mut owner, space) = setup(&server).await;
    let page = pattern(&mut owner, space, PAGE, 20).await;
    let app = instance(&mut owner, space, &page, 21, &[]).await;
    let sender = pattern(&mut owner, space, NESTING, 30).await;
    let bound = [("page", Value::Ref(app.1))];
    let sender = instance(&mut owner, space, &sender, 31, &bound).await;
    call(&mut owner, sender, "send", 32, vec![]).await;
    let (_, render) = Tab::open(&server, "Page", app, &page).await;
    let shown = ["page", "none", "given", "unseen"].map(|text| times(&render, text));
    assert_eq!(shown, [1, 1, 1, 2], "{render:?}");
}

/// Creates an instance of a pattern that another program sends, without its
/// optional input.
const CREATOR: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Default} from "@commonfabric/pattern-language";
type Shown = {title:string;[UI]:JSX.Element};
type Kind = PatternRef<{text?:string},Shown>;
type State = {kinds:Default<{kind:Kind}[],[]>;made:Default<{card:InstanceRef<Shown>}[],[]>};
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
const open = handler<void,State>((_,s)=>{for(const row of s.kinds){const card=row.kind({}); s.made.push({card});}});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),open:open(s),
    [UI]:<main><h1>page</h1>{s.made.map(row=><p>{`made ${row.card.title}`}</p>)}</main>
}));
export default Page;
"#;

const CARDS: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type Shown = {title:string;[UI]:JSX.Element};
type Kind = PatternRef<{text?:string},Shown>;
export const Card = pattern((s:PatternState<{text?:string}>)=>({title:s.text ?? "without a text",[UI]:<b>card</b>}));
type State = {page:InstanceRef<{add:Verb<{kind:Kind}>}>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Card.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s)}));
export default Page;
"#;

#[tokio::test]
async fn a_handler_creates_an_instance_without_an_optional_input() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 96).await;
    let (mut owner, space) = setup(&server).await;
    let page = pattern(&mut owner, space, CREATOR, 20).await;
    let app = instance(&mut owner, space, &page, 21, &[]).await;
    let sender = pattern(&mut owner, space, CARDS, 30).await;
    let bound = [("page", Value::Ref(app.1))];
    let sender = instance(&mut owner, space, &sender, 31, &bound).await;
    call(&mut owner, sender, "send", 32, vec![]).await;
    call(&mut owner, app, "open", 33, vec![]).await;
    let (_, render) = Tab::open(&server, "Page", app, &page).await;
    assert_eq!(times(&render, "made without a text"), 1, "{render:?}");
}
