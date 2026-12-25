//! Pages that show a list which another pattern offers (DATA-91, DATA-34).

use super::{
    instance_bindings::{instance, pattern},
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

const PAGES: [Page; 8] = [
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
