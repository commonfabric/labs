//! Saves that change what a stored field holds (LIFE-6, LIFE-12).

use super::{
    instance_bindings::{instance, pattern, upgrade},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;

const IMPORT: &str = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,type PerUser,UI} from "@commonfabric/pattern-language";
"#;

const ITEMS: &str = r#"
type Item = {title:string;tag:string;own:PerUser<Default<string,"nobody">>};
type State = {items:Default<Item[],[]>;note:Default<string,"old note">};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item",tag:"red"});});
const write = handler<void,State>((_,s)=>{for(const item of s.items) item.own="mine"; s.note="my note";});
const clear = handler<void,State>((_,s)=>{for(const item of s.items) item.tag="blue"; s.note="new note";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), write:write(s), clear:clear(s),
    tags:s.items.map(i=>({title:i.title,tag:i.tag})),
    [UI]: <div>{s.note ?? "no note"}{s.items.map(i=><p>{i.tag ?? "no tag"}<b>{i.own ?? "nothing"}</b></p>)}</div>
}));
"#;

/// The source of `ITEMS` before and after its fields become optional.
fn versions() -> (String, String) {
    let source = format!("{IMPORT}{ITEMS}");
    let mut optional = source.clone();
    for (from, to) in [
        ("tag:string", "tag?:string"),
        (
            r#"own:PerUser<Default<string,"nobody">>"#,
            "own?:PerUser<string>",
        ),
        (r#"note:Default<string,"old note">"#, "note?:string"),
        (r#"title:"item",tag:"red""#, r#"title:"item""#),
        (r#"item.tag="blue""#, "item.tag=undefined"),
        (r#"s.note="new note""#, "s.note=undefined"),
    ] {
        assert!(optional.contains(from), "{from}");
        optional = optional.replace(from, to);
    }
    (source, optional)
}

struct Page {
    _dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    app: Space,
    lock: PlanLock,
}

impl Page {
    /// Makes an instance of this source with one row.
    async fn new(source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let lock = pattern(&mut owner, space, source, 1).await;
        let app = instance(&mut owner, space, &lock, 2, &[]).await;
        call(&mut owner, app, "add", 3, vec![]).await;
        Self {
            _dir: dir,
            server,
            owner,
            space,
            app,
            lock,
        }
    }

    /// Makes an instance that reads `tag` of the rows of the page, once for each
    /// type that it declares. `tags` gives the rows, and `copied` a record for each.
    async fn reader(&mut self, types: &[&str]) -> (Space, PlanLock) {
        let (mut inputs, mut view, mut bound) = (String::new(), String::new(), vec![]);
        for (name, tag) in ["a", "b"].into_iter().zip(types) {
            inputs += &format!("{name}:InstanceRef<{{tags:{{{tag}}}[]}}>;");
            view += &format!(r#"{{s.{name}.tags.map(t=><i>{{t.tag ?? "no tag"}}</i>)}}"#);
            bound.push((name, Value::Ref(self.app.1)));
        }
        let source = format!(
            "{IMPORT}export const Page = pattern((s:PatternState<{{{inputs}}}>)=>({{\
             [UI]:<div>{view}</div>}}));"
        );
        let lock = pattern(&mut self.owner, self.space, &source, 4).await;
        let reader = instance(&mut self.owner, self.space, &lock, 5, &bound).await;
        (reader, lock)
    }

    async fn call(&mut self, verb: &str, n: u8) {
        call(&mut self.owner, self.app, verb, n, vec![]).await;
    }

    /// Checks how often a person sees each text.
    async fn shows(&self, person: u8, expected: &[(&str, usize)]) {
        let url = format!("ws://{}/ws", self.server.addr);
        let tab = socket::authenticate_url(url, person).await;
        let (_, render) = Tab::show(tab, "the page", self.app, &self.lock).await;
        let found = expected
            .iter()
            .map(|(text, _)| (*text, times(&render, text)));
        assert_eq!(found.collect::<Vec<_>>(), expected, "person {person}");
    }
}

/// The rows from before keep their values, and a row can lack one afterwards.
#[tokio::test]
async fn a_stored_field_becomes_optional() {
    let (source, optional) = versions();
    let mut page = Page::new(&source).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut page.owner, page.space, 9, grant).await;
    // An optional field reads like one that can hold `undefined`.
    let types = ["tag?:string", "tag:string|undefined"];
    let (reader, lock) = page.reader(&types).await;
    page.call("write", 6).await;
    page.shows(1, &[("red", 1), ("mine", 1), ("my note", 1)])
        .await;

    let saved = upgrade(&mut page.owner, page.space, &optional, &page.lock, 7, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    page.shows(1, &[("red", 1), ("mine", 1), ("my note", 1)])
        .await;
    // Person 2 has no value of their own, and the field has no default now.
    page.shows(2, &[("red", 1), ("nothing", 1), ("nobody", 0)])
        .await;
    page.call("add", 8).await;
    page.shows(1, &[("red", 1), ("no tag", 1), ("mine", 1), ("nothing", 1)])
        .await;
    let (_, render) = Tab::open(&page.server, "the reader", reader, &lock).await;
    assert_eq!([times(&render, "red"), times(&render, "no tag")], [2, 2]);
    page.call("clear", 10).await;
    page.shows(2, &[("red", 0), ("no tag", 2), ("no note", 1)])
        .await;
    let (_, render) = Tab::open(&page.server, "the reader", reader, &lock).await;
    assert_eq!([times(&render, "red"), times(&render, "no tag")], [0, 4]);
}

/// Another instance shows the page and reads one of its lists. It passes nothing to
/// the views of the page, so they can start to read more.
#[tokio::test]
async fn a_page_that_another_instance_shows_can_read_another_list() {
    let (source, _) = versions();
    let mut page = Page::new(&source).await;
    let (reader, lock) = page.reader(&["tag:string"]).await;
    let more = source
        .replace(
            "type State = {",
            "type State = {more:Default<{text:string}[],[]>;",
        )
        .replace(
            "s.items.push({title:\"item\",tag:\"red\"});",
            "s.items.push({title:\"item\",tag:\"red\"}); s.more.push({text:\"more\"});",
        )
        .replace("[UI]: <div>", "[UI]: <div>{s.more.map(m=><i>{m.text}</i>)}");
    let saved = upgrade(&mut page.owner, page.space, &more, &page.lock, 7, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    page.call("add", 8).await;
    page.shows(1, &[("more", 1), ("red", 2)]).await;
    let (_, render) = Tab::open(&page.server, "the reader", reader, &lock).await;
    assert_eq!(times(&render, "red"), 2);
}

/// The other instance would read no value where its pattern expects one.
#[tokio::test]
async fn a_field_that_another_instance_requires_stays_required() {
    let (source, optional) = versions();
    let mut page = Page::new(&source).await;
    let (reader, lock) = page.reader(&["tag:string"]).await;
    let saved = upgrade(&mut page.owner, page.space, &optional, &page.lock, 7, 1).await;
    let SaveResult::Rejected { diagnostics } = saved else {
        panic!("{saved:?}")
    };
    assert_eq!(diagnostics[0].rule, "upgrade", "{diagnostics:?}");
    page.call("add", 8).await;
    let (_, render) = Tab::open(&page.server, "the reader", reader, &lock).await;
    assert_eq!(times(&render, "red"), 2);
}

/// The verifier compares the types of a field, and only the store compares how it
/// holds the values. The author learns which field does not fit, and the
/// connection stays open.
#[tokio::test]
async fn a_save_that_the_stored_rows_do_not_fit_names_the_field() {
    let (source, _) = versions();
    let mut page = Page::new(&source).await;
    let next = source
        .replace("own:PerUser<Default<string", "own:PerUser<Default<Text")
        .replace("type PerUser,", "type PerUser,type Text,");
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: page.space.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), next)].into(),
            lock: Some(page.lock.to_json().unwrap().into_bytes()),
        },
    };
    for (n, check) in [(4, true), (5, false)] {
        let options = Options {
            check,
            ..options(n, Condition::ExpectedRevision(1))
        };
        let (saved, _) = save_message(&mut page.owner, save.clone(), options).await;
        let SaveResult::Rejected { diagnostics } = saved else {
            panic!("{saved:?}")
        };
        assert_eq!(diagnostics[0].rule, "migration-required", "{diagnostics:?}");
        for name in ["`items`", "`own`"] {
            let message = &diagnostics[0].message;
            assert!(message.contains(name), "{message}");
        }
    }
    page.call("add", 6).await;
    page.shows(1, &[("red", 2)]).await;
}
