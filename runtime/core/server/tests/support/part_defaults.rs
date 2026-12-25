//! What a page shows for a field that only a part of it declares. Nothing stores
//! a value for such a field yet, so it reads as its default (DATA-37).

use super::{
    instance_bindings::{designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

/// A part cannot stand twice in one template, so the page declares this one twice.
const CARD: &str = r#"pattern((s:PatternState<{title:string; count:COUNT; words:Default<Word[],[]>; none:Default<string[],[]>}>)=>({
    [UI]:<p>{`${s.title} counts ${s.count}`}{s.words.map(word=><i>{word.text}</i>)}
        {s.none.map(word=><i>{word}</i>)}{`${s.title} has ${s.none.length} and ${s.words.length}`}</p>
}))"#;

/// `Card` stands alone, in another part and in each row. `Given` has values from
/// the page.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession,type PerUser} from "@commonfabric/pattern-language";
type Word = {text:string};
const Card = CARD;
const Given = CARD;
const Around = pattern((s:PatternState<{title:string}>)=>({[UI]:<section><Card title={s.title}/></section>}));
type State = {title:Default<string,"Before">; rows:Default<{text:string}[],[{text:"One"},{text:"Two"}]>;SHOWN};
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    rename:rename(s),
    [UI]:<main>
        <Card title={s.title}/><Around title="Inside"/><Given title="Given" count={3} none={["given word"]}/>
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
        for text in [format!("{text} counts 7"), format!("{text} has 0 and 0")] {
            assert_eq!(times(&first, &text), 1, "{page}: {text}");
        }
    }
    for text in ["Given counts 3", "Given has 1 and 0", "given word"] {
        assert_eq!(times(&first, text), 1, "{page}: {text}");
    }
    let title = vec![("title", Argument::Text("After".into()))];
    call(owner, app, "rename", n, title).await;
    tab.follow(page, vec!["After counts 7"]).await;
}

/// A part that shows the rows of the page, and the place where it stands.
const LISTED: (&str, &str) = (
    r#"const Listed = pattern((s:PatternState<{rows:Line[]; mark:Default<string,"listed">}>)=>({
    [UI]:<ol>{s.rows.map(row=><li>{`${s.mark} ${row.text}`}</li>)}</ol>
}));"#,
    "<Listed rows={s.rows}/>",
);
/// A field and a place that let a page show instances.
const INSTANCES: (&str, &str) = (
    "cards:Default<{card:InstanceRef<{title:string}>}[],[]>",
    "{s.cards.map(entry=><section>{entry.card}</section>)}",
);
const COUNTS: [&str; 2] = ["Default<number,7>", "PerUser<Default<number,7>>"];

/// The browser binds this one to a column, which it keeps for the tab.
const SESSION: &str = "PerSession<Default<number,7>>";

/// The browser composes a page from the plans of its parts. If the page can show
/// instances, the server draws the parts.
#[tokio::test]
async fn a_page_shows_the_default_of_a_field_that_only_a_part_declares() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let mut pages = vec![];
    // An installation ends the open sessions of the space, so all come first.
    for count in COUNTS {
        for (field, places) in [("", ""), INSTANCES] {
            let n = 2 * pages.len() as u8 + 1;
            let source = PAGE
                .replace("CARD", CARD)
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

/// The main page of a space gets its views in another way. It is created as the
/// main page, or chosen afterwards.
#[tokio::test]
async fn the_main_page_shows_the_default_of_a_field_that_only_a_part_declares() {
    let counts = COUNTS.into_iter().chain([SESSION]);
    for (count, chosen) in counts.flat_map(|c| [(c, false), (c, true)]) {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let source = PAGE
            .replace("CARD", CARD)
            .replace("COUNT", count)
            .replace("SHOWN", "")
            .replace("INSTANCES", "");
        let mut owner = server.connect(1).await;
        let (app, lock) = if chosen {
            let space = space_for_root(&mut owner).await;
            let lock = save_as(&mut owner, space, &source, 2, true).await;
            let app = instance(&mut owner, space, &lock, 3, &[]).await;
            designate(&mut owner, app).await;
            (app, lock)
        } else {
            let modules = [("main.tsx", source.as_str())];
            let none = |_: &PlanLock| Default::default();
            let (made, lock, space) =
                instantiate_bound_root(&server, "main.tsx", &modules, none).await;
            // The installation ended the open sessions of the space.
            owner = server.connect(1).await;
            let Value::Bytes(id) = result(&made) else {
                panic!("{made:?}")
            };
            ((space.0, id.as_slice().try_into().unwrap()), lock)
        };
        let page = format!("{count} {chosen}");
        shows_defaults(&server, &mut owner, &page, (app, &lock), 90).await;
        server.stop().await;
    }
}

/// Only the server can give a part the rows of a list. It does so on each kind of
/// page, also beside a part with a default. The default of the part itself needs
/// no evidence, because the page passes nothing, and it gives none to another part.
/// The default of a field of the page is a value that the page passes (LABEL-92).
#[tokio::test]
async fn a_default_stands_beside_a_passed_list_and_is_no_evidence() {
    const PARTS: &str = r#"
import {handler,pattern,UI,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type RequiresIntegrity} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
interface Line {text:string}
DECLARED
const Strict = pattern((s:PatternState<{note:RequiresIntegrity<string,Author>}>)=>({[UI]:<p>{`strict ${s.note}`}</p>}));
const Signed = pattern((s:PatternState<{note:RequiresIntegrity<Default<string,"nobody">,Author>}>)=>({
    [UI]:<section>{`signed by ${s.note}`}<Strict note={s.note}/></section>
}));
const Claimed = pattern((s:PatternState<{note:RequiresIntegrity<Default<string,"nobody">,Author>}>)=>({
    [UI]:<p>{`claimed by ${s.note}`}</p>
}));
const Stored = pattern((s:PatternState<{note:RequiresIntegrity<Default<string,"nobody">,Author>}>)=>({
    [UI]:<p>{`stored by ${s.note}`}</p>
}));
type State = {rows:Line[]; own:Default<string,"nobody">; SHOWN};
const add = handler<{text:string},Pick<State,"rows">>(({text},s)=>{s.rows.push({text});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main><h1>top</h1>LISTED<Signed/><Claimed note="somebody"/><Stored note={s.own}/><b>bottom</b>INSTANCES</main>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let mut pages = vec![];
    let none = ("", "");
    for (listed, shown) in [(none, none), (LISTED, none), (LISTED, INSTANCES)] {
        let n = 2 * pages.len() as u8 + 1;
        let source = PARTS
            .replace("DECLARED", listed.0)
            .replace("LISTED", listed.1)
            .replace("SHOWN", shown.0)
            .replace("INSTANCES", shown.1);
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        pages.push((format!("{} {}", listed.1, shown.0), app, lock));
    }
    for (n, (page, app, lock)) in pages.iter().enumerate() {
        let (mut tab, first) = Tab::open(&server, page, *app, lock).await;
        for (text, count) in [
            ("top", 1),
            ("bottom", 1),
            ("signed by nobody", 1),
            ("strict", 0),
            ("claimed by", 0),
            ("stored by", 0),
        ] {
            assert_eq!(times(&first, text), count, "{page}: {text}");
        }
        if page.contains(LISTED.1) {
            let text = vec![("text", Argument::Text("added".into()))];
            call(&mut owner, *app, "add", 90 + n as u8, text).await;
            tab.follow(page, vec!["listed added"]).await;
        }
    }
    server.stop().await;
}

/// The page passes a value that can be absent. As for a column of a new row, an
/// absent value gives the default of the part, and the value follows when it is
/// there.
#[tokio::test]
async fn an_absent_value_that_a_page_passes_gives_the_default_of_the_part() {
    const MAYBE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
const Card = pattern((s:PatternState<{title:string; count:Default<number,7>}>)=>({[UI]:<p>{`${s.title} counts ${s.count}`}</p>}));
const Listed = pattern((s:PatternState<{count:Default<number,7>}>)=>({[UI]:<i>{`listed ${s.count}`}</i>}));
type State = {maybe?:number; rows:Default<{count?:number}[],[{},{count:2}]>; SHOWN};
const set = handler<{count:number},Pick<State,"maybe">>(({count},s)=>{s.maybe=count;});
export const Page = pattern((s:PatternState<State>)=>({
    set:set(s),
    [UI]:<main><Card title="Card" count={s.maybe}/>{s.rows.map(row=><Listed count={row.count}/>)}INSTANCES</main>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let mut pages = vec![];
    for (field, places) in [("", ""), INSTANCES] {
        let n = 2 * pages.len() as u8 + 1;
        let source = MAYBE.replace("SHOWN", field).replace("INSTANCES", places);
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        pages.push((field, app, lock));
    }
    for (n, (page, app, lock)) in pages.iter().enumerate() {
        let (mut tab, first) = Tab::open(&server, page, *app, lock).await;
        for text in ["Card counts 7", "listed 7", "listed 2"] {
            assert_eq!(times(&first, text), 1, "{page}: {text}");
        }
        let count = vec![("count", Argument::Number(Number::new(3.0)))];
        call(&mut owner, *app, "set", 90 + n as u8, count).await;
        tab.follow(page, vec!["Card counts 3"]).await;
    }
    server.stop().await;
}
