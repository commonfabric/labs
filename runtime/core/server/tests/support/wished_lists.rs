//! Pages that show a list which another pattern offers (DATA-91, DATA-34).

use super::{
    instance_bindings::{instance, open_view, pattern, upgrade},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

/// Offers its tags as records, as rows that a filter keeps, and as texts.
const ROOT: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Tag {text:string;size:number}
type State = {tags:Default<Tag[],[]>};
const add = handler<{text:string;size:number},State>(({text,size},s)=>{s.tags.push({text,size});});
export const Root = pattern((s:PatternState<State>)=>({
    add:add(s),
    records:s.tags.map(tag=>({text:tag.text,size:tag.size})),
    large:s.tags.filter(tag=>tag.size>1),
    words:s.tags.map(tag=>tag.text)
}));
"#;

/// What a page looks up, how it shows one item, and the texts that it shows
/// for the tags "Red" of size 1 and "Blue" of size 2.
struct Page {
    lookup: &'static str,
    item: &'static str,
    shows: &'static [&'static str],
}

const PAGES: [Page; 9] = [
    Page {
        lookup: r#"tags:Wish<Tag[],"SOURCE","records">"#,
        item: "tag.text",
        shows: &["Red", "Blue", "some"],
    },
    Page {
        lookup: r#"tags?:Wish<Tag[],"SOURCE","records">"#,
        item: "tag.text",
        shows: &["Red", "Blue", "some"],
    },
    Page {
        lookup: r#"tags:Wish<{text:string}[],"SOURCE","records">"#,
        item: "tag.text",
        shows: &["Red", "Blue", "some"],
    },
    Page {
        lookup: r#"tags:Wish<Tag[],"SOURCE","large">"#,
        item: "tag.text",
        shows: &["Blue", "some"],
    },
    Page {
        lookup: r#"tags:Wish<string[],"SOURCE","words">"#,
        item: "tag",
        shows: &["Red", "Blue", "some"],
    },
    Page {
        lookup: r#"tags:Wish<{name:string}[],"SOURCE","records">"#,
        item: "tag.name",
        shows: &["unavailable"],
    },
    Page {
        lookup: r#"tags:Wish<{text:string;size:string}[],"SOURCE","records">"#,
        item: "tag.text",
        shows: &["unavailable"],
    },
    Page {
        lookup: r#"tags?:Wish<{text:string;size:string}[],"SOURCE","records">"#,
        item: "tag.text",
        shows: &["unavailable"],
    },
    Page {
        lookup: r#"tags?:Wish<Tag[],"SOURCE","missing">"#,
        item: "tag.text",
        shows: &["nothing"],
    },
];

const TEXTS: [&str; 8] = [
    "Red",
    "Blue",
    "Green",
    "Own",
    "some",
    "nothing",
    "unavailable",
    "copied",
];

impl Page {
    /// The page also stores a row of the same `interface`, which it does not
    /// show.
    fn source(&self, from: &str) -> String {
        let absent = if self.lookup.starts_with("tags?") {
            r#"s.tags===undefined ? <i>nothing</i> : "#
        } else {
            ""
        };
        let count = if absent.is_empty() {
            "s.tags.length"
        } else {
            "s.tags?.length ?? 0"
        };
        format!(
            r#"
import {{pattern,handler,UI,isUnavailable,type PatternState,type Default,type Wish}} from "@commonfabric/pattern-language";
interface Tag {{text:string;size:number}}
type State = {{own:Default<Tag[],[{{text:"Own";size:1}}]>;note:Default<string,"">;{lookup}}};
const copy = handler<{{}},State>((_,s)=>{{s.note=`copied ${{{count}}}`;}});
export const Page = pattern((s:PatternState<State>)=>({{
    copy:copy(s),
    [UI]:<main><h1>Tags</h1><b>{{s.note}}</b>{{isUnavailable(s.tags) ? <i>unavailable</i> : {absent}<div>
        <p>{{s.tags.length===0 ? "empty" : "some"}}</p>
        <ul>{{s.tags.map(tag=><li>{{{item}}}</li>)}}</ul>
    </div>}}</main>
}}));
"#,
            lookup = self.lookup.replace("SOURCE", from),
            item = self.item,
        )
    }
}

fn shown(render: &[u8]) -> Vec<&'static str> {
    let texts = TEXTS.into_iter();
    texts.filter(|text| times(render, text) > 0).collect()
}

async fn add(owner: &mut Socket, root: Space, n: u8, text: &str, size: f64) {
    let arguments = vec![
        ("text", Argument::Text(text.into())),
        ("size", Argument::Number(Number::new(size))),
    ];
    call(owner, root, "add", n, arguments).await;
}

/// Opens each page in `space`, and then adds a tag to the root.
async fn check(server: &Server, owner: &mut Socket, root: Space, space: Space, from: &str) {
    add(owner, root, 90, "Red", 1.0).await;
    add(owner, root, 91, "Blue", 2.0).await;
    let mut pages: Vec<(&Page, Space, PlanLock)> = vec![];
    for (n, page) in PAGES.iter().enumerate() {
        let n = 2 * n as u8 + 20;
        let lock = pattern(owner, space, &page.source(from), n).await;
        let app = instance(owner, space, &lock, n + 1, &[]).await;
        pages.push((page, app, lock));
    }
    let mut tabs = vec![];
    for (page, app, lock) in pages {
        let (tab, first) = Tab::open(server, page.lookup, app, &lock).await;
        assert_eq!(shown(&first), page.shows, "{from}: {}", page.lookup);
        assert_eq!(times(&first, "Tags"), 1, "{from}: {}", page.lookup);
        tabs.push((page, app, tab));
    }
    add(owner, root, 92, "Green", 3.0).await;
    for (n, (page, app, mut tab)) in tabs.into_iter().enumerate() {
        if page.shows.contains(&"some") {
            tab.follow(page.lookup, vec!["Green"]).await;
            call(owner, app, "copy", 100 + n as u8, vec![]).await;
            tab.follow(page.lookup, vec!["copied"]).await;
        }
    }
}

async fn start(dir: &std::path::Path) -> Server {
    fs::write(dir.join("creation.json"), r#"{"default":4}"#).unwrap();
    Server::start(dir, 99).await
}

fn root(space: Space, frame: &FrameMessage) -> Space {
    let Value::Bytes(root) = result(frame) else {
        panic!("{frame:?}")
    };
    (space.0, root.as_slice().try_into().unwrap())
}

#[tokio::test]
async fn a_page_shows_a_list_that_the_viewers_home_offers() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let (mut owner, space) = setup(&server).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, home) =
        install_instance_of(&server, 1, 1, "main.tsx", &modules, |_| [].into(), true).await;
    check(&server, &mut owner, root(home, &frame), space, "home").await;
}

#[tokio::test]
async fn a_page_shows_a_list_that_the_root_of_the_space_offers() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    check(&server, &mut owner, root(space, &frame), space, "space").await;
}

/// Gives each item of the list to a part.
const PARTS: &str = r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Tag = {text:string;size:number};
const Part = pattern((s:PatternState<{tag:Tag}>)=>({[UI]:<b>{`part ${s.tag.text} ${s.tag.size}`}</b>}));
export const Page = pattern((s:PatternState<{tags:Wish<Tag[],"space","records">}>)=>({
    [UI]:<main>{isReady(s.tags) && s.tags.map(tag=><p><Part tag={tag}/></p>)}</main>
}));
"#;

#[tokio::test]
async fn a_part_shows_an_item_of_a_wished_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    let root = root(space, &frame);
    add(&mut owner, root, 90, "Red", 1.0).await;
    let lock = pattern(&mut owner, space, PARTS, 20).await;
    let app = instance(&mut owner, space, &lock, 21, &[]).await;
    let (mut tab, first) = Tab::open(&server, "parts", app, &lock).await;
    assert_eq!(times(&first, "part Red 1"), 1);
    add(&mut owner, root, 91, "Blue", 2.0).await;
    tab.follow("parts", vec!["part Blue 2"]).await;
}

/// Looks up a list in the viewer's home and one in the space. Its handlers write
/// a field of the viewer, a field that everyone shares, and both.
const BOTH: &str = r#"
import {pattern,handler,UI,isReady,type PatternState,type PerUser,type Default,type Wish} from "@commonfabric/pattern-language";
type State = {
    mine:Wish<{text:string}[],"home","records">;
    ours:Wish<{text:string}[],"space","records">;
    prepared:PerUser<Default<boolean,false>>;
    note:Default<string,"no note">;
};
const prepare = handler<{},State>((_,s)=>{s.prepared=true;});
const write = handler<{},State>((_,s)=>{s.note="a note";});
const finish = handler<{},State>((_,s)=>{s.prepared=false;s.note=`${s.mine.length} and ${s.ours.length}`;});
export const Page = pattern((s:PatternState<State>)=>({
    prepare:prepare(s),write:write(s),finish:finish(s),
    [UI]:<main><h1>{s.note}</h1><h2>{s.prepared ? "prepared" : "waiting"}</h2>
        <ul>{isReady(s.mine) && s.mine.map(tag=><li>{`mine ${tag.text}`}</li>)}</ul>
        <ol>{isReady(s.ours) && s.ours.map(tag=><li>{`ours ${tag.text}`}</li>)}</ol>
    </main>
}));
"#;

#[tokio::test]
async fn a_page_with_two_wished_lists_saves_its_own_fields() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let mut owner = server.connect(1).await;
    let mut roots = vec![];
    for number in [1, 12] {
        let modules = [("main.tsx", ROOT)];
        let (frame, _, space) = install_instance_of(
            &server,
            1,
            number,
            "main.tsx",
            &modules,
            |_| [].into(),
            true,
        )
        .await;
        roots.push((root(space, &frame), space));
    }
    let [(home, _), (shared, space)] = roots[..] else {
        unreachable!()
    };
    add(&mut owner, home, 90, "Red", 1.0).await;
    add(&mut owner, shared, 91, "Blue", 2.0).await;
    add(&mut owner, shared, 92, "Green", 3.0).await;
    let lock = pattern(&mut owner, space, BOTH, 20).await;
    let app = instance(&mut owner, space, &lock, 21, &[]).await;

    let (mut tab, first) = Tab::open(&server, "both", app, &lock).await;
    for text in ["no note", "waiting", "mine Red", "ours Blue", "ours Green"] {
        assert_eq!(times(&first, text), 1, "{text}");
    }
    let presses = [
        ("prepare", "prepared"),
        ("write", "a note"),
        ("finish", "1 and 2"),
    ];
    for (n, (verb, text)) in presses.into_iter().enumerate() {
        call(&mut owner, app, verb, 100 + n as u8, vec![]).await;
        tab.follow(verb, vec![text]).await;
    }
    add(&mut owner, home, 93, "Pink", 1.0).await;
    tab.follow("home", vec!["mine Pink"]).await;
    add(&mut owner, shared, 94, "Grey", 1.0).await;
    tab.follow("space", vec!["ours Grey"]).await;
}

/// Offers a list whose texts only one person may read after `hide`.
const PRIVATE: &str = r#"
import {pattern,handler,type PatternState,type Default,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Tag {text:Confidential<string,Mine>;size:number}
type State = {tags:Default<Tag[],[]>};
const add = handler<{text:string;size:number},State>(({text,size},s)=>{s.tags.push({text,size});});
const hide = handler<{text:Confidential<string,Mine>},State>(({text},s)=>{for (const tag of s.tags) tag.text=text;});
export const Root = pattern((s:PatternState<State>)=>({
    add:add(s),hide:hide(s),records:s.tags.map(tag=>({text:tag.text,size:tag.size}))
}));
"#;

/// Shows the sizes that a list of the space has, or also its texts.
const SIZES: &str = r#"
import {pattern,UI,isUnavailable,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{tags:Wish<ITEM[],"space","records">}>)=>({
    [UI]:<main><h1>Tags</h1>{isUnavailable(s.tags) ? <i>unavailable</i>
        : <ul>{s.tags.map(tag=><li>{SHOWN}</li>)}</ul>}</main>
}));
"#;

/// Someone who may not read a field of the offered records gets the page without
/// that field. Today the whole list is missing for them, also where the page does
/// not name the field.
#[tokio::test]
async fn a_page_shows_no_field_of_a_list_that_its_viewer_may_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", PRIVATE)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    let reader = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 9, reader).await;
    let root = root(space, &frame);
    add(&mut owner, root, 90, "Blue", 7.0).await;
    let text = vec![("text", Argument::Text("Red".into()))];
    call(&mut owner, root, "hide", 91, text).await;
    let pages = [
        ("{size:number}", "`size ${tag.size}`", "size 7"),
        (
            "{text:string;size:number}",
            "`size ${tag.size} of ${tag.text}`",
            "size 7 of Red",
        ),
    ];
    for (n, (item, shown, text)) in pages.into_iter().enumerate() {
        let source = SIZES.replace("ITEM", item).replace("SHOWN", shown);
        let n = 2 * n as u8 + 20;
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        for signer in [1, 2] {
            let url = format!("ws://{}/ws", server.addr);
            let mut socket = socket::authenticate_url(url.clone(), signer).await;
            let view = lock.views.active["entry#Page.[UI]"];
            let sent = open_view(&mut socket, subscription(app.0, app.1, view)).await;
            let sent = sent.encode().unwrap();
            let own = signer == 1 && item.contains("text");
            assert_eq!(times(&sent, "Red") > 0, own, "{item}, {signer}");

            let socket = socket::authenticate_url(url, signer).await;
            let (_, render) = Tab::show(socket, item, app, &lock).await;
            assert_eq!(times(&render, "Tags"), 1, "{item}, {signer}");
            assert_eq!(times(&render, "Red") > 0, own, "{item}, {signer}");
            if signer == 1 {
                assert_eq!(times(&render, text), 1, "{item}");
            }
        }
    }
}

/// A page with a field of its own. `WISH` is an input that a later version adds.
const GROWING: &str = r#"
import {pattern,handler,UI,isReady,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type State = {note:Default<string,"no note">;WISH};
const write = handler<{},State>((_,s)=>{s.note=`${s.note} more`;});
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s),
    [UI]:<main><h1>{s.note}</h1>SHOWN</main>
}));
"#;

#[tokio::test]
async fn a_new_version_of_a_page_can_look_up_a_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(dir.path()).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    add(&mut owner, root(space, &frame), 90, "Red", 1.0).await;
    let source = GROWING.replace("WISH", "").replace("SHOWN", "");
    let mut lock = pattern(&mut owner, space, &source, 20).await;
    let app = instance(&mut owner, space, &lock, 21, &[]).await;
    call(&mut owner, app, "write", 22, vec![]).await;
    let mut note = "no note more".to_owned();
    let items = [("tag.text", "Red"), ("`size ${tag.size}`", "size 1")];
    let wish = r#"tags:Wish<{text:string;size:number}[],"space","records">"#;
    for (n, (item, text)) in items.into_iter().enumerate() {
        let list = format!("{{isReady(s.tags) && s.tags.map(tag=><p>{{{item}}}</p>)}}");
        let source = GROWING.replace("WISH", wish).replace("SHOWN", &list);
        let n = n as u8;
        let saved = upgrade(&mut owner, space, &source, &lock, 30 + n, 1 + u64::from(n)).await;
        let SaveResult::Accepted { lock: next, .. } = saved else {
            panic!("{item}: {saved:?}")
        };
        lock = PlanLock::parse(std::str::from_utf8(&next).unwrap()).unwrap();
        let (mut tab, first) = Tab::open(&server, item, app, &lock).await;
        assert_eq!([&note, text].map(|t| times(&first, t)), [1, 1], "{item}");
        call(&mut owner, app, "write", 40 + n, vec![]).await;
        note += " more";
        tab.follow(item, vec![&note]).await;
    }
}
