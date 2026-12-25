//! What a page shows for a field that only a part of it declares. Nothing stores
//! a value for such a field yet, so it reads as its default (DATA-37).

use super::{
    instance_bindings::{designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// `Card` stands alone, in another part and in each row, and once with a value
/// from the page.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerUser} from "@commonfabric/pattern-language";
const Card = pattern((s:PatternState<{title:string; count:COUNT; words:Default<string[],["first word"]>; none:Default<string[],[]>}>)=>({
    [UI]:<p>{`${s.title} counts ${s.count}`}{s.words.map(word=><i>{word}</i>)}
        {s.none.map(word=><i>{word}</i>)}{`${s.title} has ${s.none.length}`}</p>
}));
const Around = pattern((s:PatternState<{title:string}>)=>({[UI]:<section><Card title={s.title}/></section>}));
type State = {title:Default<string,"Before">; rows:Default<{text:string}[],[{text:"One"},{text:"Two"}]>;SHOWN};
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    rename:rename(s),
    [UI]:<main>
        <Card title={s.title}/><Around title="Inside"/><Card title="Given" count={3} none={["given word"]}/>
        {s.rows.map(row=><li><Card title={row.text}/></li>)}INSTANCES
    </main>
}));
"#;

/// Opens the page, and changes a value that it passes to a part.
async fn shows_defaults(
    server: &Server,
    owner: &mut Socket,
    page: &str,
    (app, lock): (Space, &PlanLock),
    n: u8,
) {
    let (mut tab, first) = Tab::open(server, page, app, lock).await;
    for text in ["Before", "Inside", "One", "Two"] {
        for text in [format!("{text} counts 7"), format!("{text} has 0")] {
            assert_eq!(times(&first, &text), 1, "{page}: {text}");
        }
    }
    for text in ["Given counts 3", "Given has 1", "given word"] {
        assert_eq!(times(&first, text), 1, "{page}: {text}");
    }
    assert_eq!(times(&first, "first word"), 5, "{page}");
    let title = vec![("title", Argument::Text("After".into()))];
    call(owner, app, "rename", n, title).await;
    tab.follow(page, vec!["After counts 7"]).await;
}

const COUNTS: [&str; 2] = ["Default<number,7>", "PerUser<Default<number,7>>"];

/// The browser composes a page from the plans of its parts. If the page can show
/// instances, the server draws the parts.
#[tokio::test]
async fn a_page_shows_the_default_of_a_field_that_only_a_part_declares() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let field = "cards:Default<{card:InstanceRef<{title:string}>}[],[]>";
    let places = "{s.cards.map(entry=><section>{entry.card}</section>)}";
    let mut pages = vec![];
    // An installation ends the open sessions of the space, so all come first.
    for count in COUNTS {
        for (field, places) in [("", ""), (field, places)] {
            let n = 2 * pages.len() as u8 + 1;
            let source = PAGE
                .replace("COUNT", count)
                .replace("SHOWN", field)
                .replace("INSTANCES", places);
            let lock = pattern(&mut owner, space, &source, n).await;
            let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
            pages.push((format!("{count} {field}"), app, lock));
        }
    }
    for (n, (page, app, lock)) in pages.iter().enumerate() {
        shows_defaults(&server, &mut owner, page, (*app, lock), 90 + n as u8).await;
    }
    server.stop().await;
}

/// The main page of a space gets its views in another way.
#[tokio::test]
async fn the_main_page_shows_the_default_of_a_field_that_only_a_part_declares() {
    for count in COUNTS {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = space_for_root(&mut owner).await;
        let source = PAGE
            .replace("COUNT", count)
            .replace("SHOWN", "")
            .replace("INSTANCES", "");
        let lock = save_as(&mut owner, space, &source, 2, true).await;
        let app = instance(&mut owner, space, &lock, 3, &[]).await;
        designate(&mut owner, app).await;
        shows_defaults(&server, &mut owner, count, (app, &lock), 90).await;
        server.stop().await;
    }
}

/// The server draws these parts, because the page can show instances. A default
/// replaces no list that the page passes, and it has no evidence (LABEL-92).
#[tokio::test]
async fn a_default_replaces_no_passed_list_and_meets_no_requirement() {
    const PARTS: &str = r#"
import {handler,pattern,UI,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type RequiresIntegrity} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Rows = Default<{text:string}[],[{text:"passed"}]>;
const Listed = pattern((s:PatternState<{rows:Default<{text:string}[],[{text:"unused"}]>}>)=>({
    [UI]:<ol>{s.rows.map(row=><li>{`listed ${row.text}`}</li>)}</ol>
}));
const Signed = pattern((s:PatternState<{note:RequiresIntegrity<Default<string,"unsigned">,Author>}>)=>({[UI]:<p>{`note ${s.note}`}</p>}));
type State = {rows:Rows; cards:Default<{card:InstanceRef<{title:string}>}[],[]>};
const add = handler<{text:string},Pick<State,"rows">>(({text},s)=>{s.rows.push({text});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main><h1>top</h1><Listed rows={s.rows}/><Signed/><b>bottom</b>
        {s.cards.map(entry=><section>{entry.card}</section>)}</main>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, PARTS, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let (mut tab, first) = Tab::open(&server, "page", app, &lock).await;
    for (text, count) in [
        ("top", 1),
        ("bottom", 1),
        ("listed passed", 1),
        ("unused", 0),
        ("unsigned", 0),
    ] {
        assert_eq!(times(&first, text), count, "{text}");
    }
    let text = vec![("text", Argument::Text("added".into()))];
    call(&mut owner, app, "add", 90, text).await;
    tab.follow("page", vec!["listed added"]).await;
    server.stop().await;
}
