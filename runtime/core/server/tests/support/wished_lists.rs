//! Which lists and records of a root a wish finds.

use super::{
    instance_bindings::{designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, paints, send},
    *,
};
use commonfabric_core_protocol::argument::Argument;

const ROOT: &str = r#"
import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type Item = {title:string; note?:string};
type State = {items:Default<Item[],[]>; name:Default<string,"One">};
const add = handler<{title:string},State>(({title},s)=>{ s.items.push({title,note:"kept"}); });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    stored:s.items,
    mapped:s.items.map((x)=>({title:x.title})),
    whole:s.items.map((x)=>({title:x.title,note:x.note})),
    titles:s.items.map((x)=>x.title),
    made:{title:s.name},
    wider:{title:s.name,note:s.name},
    [UI]:<p>Home</p>
}));
"#;

const PAGE: &str = r#"
import {isReady,pattern,UI,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Item = {title:string};
type State = {found:Wish<TYPE,"space","NAME">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main>{isReady(s.found) ? SHOW : null}</main>
}));
export default Page;
"#;

const HANDLER: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Item = {title:string};
type State = {found?:Wish<TYPE,"space","NAME">; told:Default<string,"nothing">};
const tell = handler<{},State>((_,s)=>{ const found = s.found; s.told = `found ${TITLE}`; });
export const Page = pattern((s:PatternState<State>)=>({tell:tell(s), [UI]:<main>{s.told}</main>}));
export default Page;
"#;

/// The type of a wish, and how a page and a handler read a title from it.
struct Form {
    ty: &'static str,
    show: &'static str,
    title: &'static str,
    expected: &'static str,
}

const ITEMS: Form = Form {
    ty: "Item[]",
    show: "s.found.map((x)=><b>{x.title}</b>)",
    title: r#"found?.[0]?.title ?? """#,
    expected: "Ann",
};
const TEXTS: Form = Form {
    ty: "string[]",
    show: "s.found.map((x)=><b>{x}</b>)",
    title: r#"found?.[0] ?? """#,
    expected: "Ann",
};
const ITEM: Form = Form {
    ty: "Item",
    show: "<b>{s.found.title}</b>",
    title: r#"found?.title ?? """#,
    expected: "One",
};

/// The outputs of the root, with the type that a wish asks for.
const WISHES: [(&str, &Form); 6] = [
    ("stored", &ITEMS),
    ("mapped", &ITEMS),
    ("whole", &ITEMS),
    ("titles", &TEXTS),
    ("made", &ITEM),
    ("wider", &ITEM),
];

/// A server whose root offers one item with the title "Ann".
async fn with_root(server: &Server) -> (Socket, ([u8; 32], [u8; 32])) {
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let lock = save_as(&mut owner, space, ROOT, 1, true).await;
    let root = instance(&mut owner, space, &lock, 2, &[]).await;
    designate(&mut owner, root).await;
    let title = vec![("title", Argument::Text("Ann".into()))];
    call(&mut owner, root, "add", 3, title).await;
    (owner, space)
}

/// A list and a record are found by the names of their fields, as an instance's
/// are (DATA-34). A field that the reader does not name is left out.
#[tokio::test]
async fn a_wish_finds_a_list_and_a_record_by_the_names_of_their_fields() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = with_root(&server).await;
    let mut wrong = vec![];
    for (n, (name, form)) in (10..).step_by(2).zip(WISHES) {
        let source = PAGE.replace("TYPE", form.ty).replace("NAME", name);
        let source = source.replace("SHOW", form.show);
        let page = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        let (_tab, shown) = Tab::open(&server, "wish", app, &page).await;
        if !paints(&shown, form.expected) {
            wrong.push(name);
        }
    }
    server.stop().await;
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A handler finds the same values as a page.
#[tokio::test]
async fn a_handler_finds_a_wished_list_and_record_by_the_names_of_their_fields() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = with_root(&server).await;
    let mut wrong = vec![];
    for (n, (name, form)) in (10..).step_by(3).zip(WISHES) {
        let source = HANDLER.replace("TYPE", form.ty).replace("NAME", name);
        let source = source.replace("TITLE", form.title);
        let page = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        let reply = send(&mut owner, app, "tell", n + 2, vec![]).await;
        let (_tab, shown) = Tab::open(&server, "told", app, &page).await;
        if !paints(&shown, &format!("found {}", form.expected)) {
            wrong.push((name, reply));
        }
    }
    server.stop().await;
    assert!(wrong.is_empty(), "{wrong:#?}");
}
