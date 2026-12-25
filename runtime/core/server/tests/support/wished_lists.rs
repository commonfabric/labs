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
import {handler,isReady,pattern,UI,type Default,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Item = {title:string};
type State = {found:Wish<TYPE,"space","NAME">; told:Default<string,"nothing">};
const tell = handler<{},State>((_,s)=>{ if (isReady(s.found)) { s.told = `found ${TITLE}`; } });
export const Page = pattern((s:PatternState<State>)=>({
    tell:tell(s),
    [UI]:<main><i>{s.told}</i>{isReady(s.found) ? SHOW : null}</main>
}));
export default Page;
"#;

/// A list and a record are found by the names of their fields, as an instance's
/// are (DATA-34). A field that the reader does not name is left out.
#[tokio::test]
async fn a_wish_finds_a_list_and_a_record_by_the_names_of_their_fields() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let lock = save_as(&mut owner, space, ROOT, 1, true).await;
    let root = instance(&mut owner, space, &lock, 2, &[]).await;
    designate(&mut owner, root).await;
    let title = vec![("title", Argument::Text("Ann".into()))];
    call(&mut owner, root, "add", 3, title).await;

    let list = (
        "Item[]",
        "s.found[0]?.title ?? \"\"",
        "s.found.map((x)=><b>{x.title}</b>)",
        "Ann",
    );
    let texts = (
        "string[]",
        "s.found[0] ?? \"\"",
        "s.found.map((x)=><b>{x}</b>)",
        "Ann",
    );
    let record = ("Item", "s.found.title", "<b>{s.found.title}</b>", "One");
    let mut wrong = vec![];
    for (n, (name, (ty, read, show, title))) in [
        ("stored", list),
        ("mapped", list),
        ("whole", list),
        ("titles", texts),
        ("made", record),
        ("wider", record),
    ]
    .into_iter()
    .enumerate()
    {
        let source = PAGE.replace("TYPE", ty).replace("NAME", name);
        let source = source.replace("TITLE", read).replace("SHOW", show);
        let n = 10 + 4 * n as u8;
        let page = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        let (_tab, before) = Tab::open(&server, "wish", app, &page).await;
        let refused = send(&mut owner, app, "tell", n + 2, vec![]).await;
        let (_tab, after) = Tab::open(&server, "told", app, &page).await;
        let seen = [
            paints(&before, title),
            paints(&after, &format!("found {title}")),
        ];
        if seen != [true, true] {
            wrong.push(format!("{name}: {seen:?} {refused:?}"));
        }
    }
    server.stop().await;
    assert!(wrong.is_empty(), "{wrong:#?}");
}
