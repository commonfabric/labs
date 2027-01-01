//! Pages with parts that cannot be drawn (CLIENT-41).

use super::{
    instance_bindings::{address, instance, pattern, root_instance, save_with},
    part_lookups::{Tab, call, times},
    part_requirements::{adder, lineage, text},
    *,
};
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

const UNAVAILABLE: &str = "This page does not exist, or you cannot open it.";

/// The page leaves out a field of `Stored` that has no default. The button of
/// `Writer` writes a field of the page.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSpace,type PerUser} from "@commonfabric/pattern-language";
type Count = {count:SCOPE<Default<number,0>>};
const press = handler<{},Count>((_,s)=>{s.count+=1;});
const Named = pattern((s:PatternState<{name:string}>)=>({[UI]:<i>{s.name}</i>}));
const Stored = pattern((s:PatternState<{count?:SCOPE<number>}>)=>({[UI]:<p>{s.count === undefined ? "no count" : "has count"}</p>}));
const Writer = pattern((s:PatternState<Count>)=>({[UI]:<button onClick={press(s)}>count {s.count}</button>}));
const Around = pattern((_:PatternState<{}>)=>({[UI]:<section><b>around</b><Stored/></section>}));
type State = Count & {title:Default<string,"first title">; rows:Default<{text:string}[],[{text:"one"},{text:"two"}]>;SHOWN};
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    rename:rename(s),
    [UI]: <main>
        <h1>{s.title}</h1><Named name="beside"/><Stored/><Writer count={s.count}/><Around/>
        {s.rows.map(row=><li><Named name={row.text}/><Stored/></li>)}INSTANCES
    </main>
}));
"#;

/// A page with a part that needs more than its limit until somebody writes the
/// text. It also shows each part that another program adds. The server draws the
/// parts, because the page can show instances.
const OPEN_PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState} from "@commonfabric/pattern-language";
type Kind = PatternRef<{text:string;secret:string},{[UI]:JSX.Element}>;
type State = {text:Default<string,"empty">; kinds:Default<{kind:Kind}[],[]>; cards:Default<{card:InstanceRef<{title:string}>}[],[]>};
const write = handler<{text:string},Pick<State,"text">>(({text},s)=>{s.text=text;});
const add = handler<{kind:Kind},Pick<State,"kinds">>(({kind},s)=>{s.kinds.push({kind});});
const Long = pattern((s:PatternState<{text:string}>)=>({[UI]:<p>{`length ${"x".repeat(s.text==="empty" ? 20000000 : 4).length}`}</p>}));
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s), add:add(s),
    [UI]:<main><b>{`page ${s.text}`}</b><Long text={s.text}/>{s.kinds.map(row=><row.kind text={s.text} secret={s.text}/>)}
        {s.cards.map(entry=><section>{entry.card}</section>)}</main>
}));
"#;

/// A missing field affects only the parts that need it. A writer can use
/// the field the page passes wherever the server composes the page.
#[tokio::test]
async fn a_part_that_cannot_be_drawn_leaves_the_rest_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let field = "cards:Default<{card:InstanceRef<{title:string}>}[],[]>";
    let places = "{s.cards.map(entry=><section>{entry.card}</section>)}";
    let mut pages = vec![];
    for scope in ["PerUser", "PerSpace"] {
        for (field, places) in [("", ""), (field, places)] {
            let n = 2 * pages.len() as u8 + 1;
            let source = PAGE
                .replace("SCOPE", scope)
                .replace("SHOWN", field)
                .replace("INSTANCES", places);
            let lock = pattern(&mut owner, space, &source, n).await;
            let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
            // Without instances the browser composes the page when
            // `Stored` needs a per-user field with no default.
            let writer = !field.is_empty() || scope == "PerSpace";
            let stored = if scope == "PerSpace" { 4 } else { 0 };
            pages.push((format!("{scope} {field}"), app, lock, writer, stored));
        }
    }
    for (n, (page, app, lock, writer, stored)) in pages.into_iter().enumerate() {
        let (mut tab, first) = Tab::open(&server, &page, app, &lock).await;
        for text in ["first title", "beside", "around", "one", "two"] {
            assert_eq!(times(&first, text), 1, "{page}: {text}");
        }
        // The four copies of `Stored` can read an omitted space input as
        // `undefined`. A missing per-user field leaves its part unavailable.
        assert_eq!(times(&first, "no count"), stored, "{page}");
        assert_eq!(times(&first, "has count"), 0, "{page}");
        let drawn = usize::from(writer);
        assert_eq!(times(&first, "count "), drawn, "{page}: {first:?}");
        assert_eq!(
            times(&first, UNAVAILABLE),
            5 - drawn - stored,
            "{page}: {first:?}"
        );
        // The page follows a change, and an unchanged text is not sent again.
        let title = vec![("title", Argument::Text("second title".into()))];
        call(&mut owner, app, "rename", 90 + n as u8, title).await;
        let update = tab.follow(&page, vec!["second title"]).await;
        assert_eq!(times(&update, UNAVAILABLE), 0, "{page}");
    }
    server.stop().await;
}

/// A part that needs more than its limit loses its place until it needs less.
#[tokio::test]
async fn a_part_that_reaches_a_limit_on_the_server_returns_when_it_needs_less() {
    const LONG: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
const Long = pattern((s:PatternState<{size:number}>)=>({[UI]:<p>{`length ${"x".repeat(s.size).length}`}</p>}));
type State = {size:Default<number,3>; cards:Default<{card:InstanceRef<{title:string}>}[],[]>};
const resize = handler<{size:number},Pick<State,"size">>(({size},s)=>{s.size=size;});
export const Page = pattern((s:PatternState<State>)=>({
    resize:resize(s),
    [UI]: <main><h1>size {s.size}</h1><Long size={s.size}/>
        {s.cards.map(entry=><section>{entry.card}</section>)}</main>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, LONG, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let (mut tab, first) = Tab::open(&server, "page", app, &lock).await;
    assert_eq!(times(&first, "length 3"), 1, "{first:?}");
    assert_eq!(times(&first, UNAVAILABLE), 0, "{first:?}");
    let size = |size: f64| vec![("size", Argument::Number(Number::new(size)))];
    call(&mut owner, app, "resize", 90, size(2e7)).await;
    let failed = tab.follow("page", vec![UNAVAILABLE]).await;
    assert_eq!(times(&failed, UNAVAILABLE), 1, "{failed:?}");
    call(&mut owner, app, "resize", 91, size(4.0)).await;
    tab.follow("page", vec!["length 4"]).await;
    server.stop().await;
}

/// A browser of an earlier release ends the page if the server names a part that
/// cannot be drawn, and a tab can stay open over an update of the server. Such a
/// tab gets the page with an empty place, and follows the part when it returns.
#[tokio::test]
async fn an_older_browser_gets_an_empty_place_for_a_part_that_cannot_be_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", OPEN_PAGE)];
    let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
    let content = r#"{`length ${"x".repeat(s.text==="empty" ? 20000000 : 4).length}`}"#;
    let part = adder("{text:string;secret:string}", content);
    let saved = save_with(&mut owner, space, &part, 2, lineage(2)).await;
    // The queue of the space draws the page of its root, which cannot show the
    // part of another program. The directory draws those of the other instances.
    for (n, name, parts) in [(10, "root", 1), (20, "another instance", 2)] {
        let app = match name {
            "root" => root_instance(&mut owner, space, &lock, n).await,
            _ => instance(&mut owner, space, &lock, n, &[]).await,
        };
        if parts == 2 {
            let bound = [("page", address(&server, app))];
            let part = instance(&mut owner, space, &saved, n + 1, &bound).await;
            call(&mut owner, part, "add", n + 2, text("name", "part")).await;
        }
        let mut tabs = vec![];
        for (features, named) in [(vec!["base"], 0), (vec!["base", "failed-parts"], parts)] {
            let title = format!("{name} {features:?}");
            let (tab, first) = Tab::open_as(&server, &features, &title, app, &lock).await;
            assert_eq!(times(&first, "page empty"), 1, "{title}");
            assert_eq!(times(&first, "length "), 0, "{title}");
            assert_eq!(times(&first, UNAVAILABLE), named, "{title}");
            tabs.push((title, tab));
        }
        call(&mut owner, app, "write", n + 3, text("text", "written")).await;
        for (title, mut tab) in tabs {
            let update = tab.follow(&title, vec!["page written", "length 4"]).await;
            assert_eq!(times(&update, UNAVAILABLE), 0, "{title}");
        }
    }
    server.stop().await;
}
