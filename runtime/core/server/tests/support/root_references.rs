//! Evidence about #11191: pages at the root of their space that show other
//! instances, and roots that another instance reads. Each test prints a line for
//! each case and fails at its end if a case differs from what a person expects.

use super::{
    instance_bindings::{instance, open_view, pattern},
    part_lookups::{Tab, call, send, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;
use std::time::Duration;

/// How often a new tab paints each text, or who gives the page up.
async fn painted<const N: usize>(
    server: &Server,
    viewer: u8,
    app: Space,
    lock: &PlanLock,
    texts: [&str; N],
) -> Result<[usize; N], String> {
    let view = lock.views.active["entry#Page.[UI]"];
    let url = format!("ws://{}/ws", server.addr);
    let mut tab = socket::authenticate_url(url, viewer).await;
    let reply = match open_view(&mut tab, subscription(app.0, app.1, view)).await {
        ServerMessage::Refusal(refusal) => return Err(format!("server: {:?}", refusal.reason)),
        reply => reply,
    };
    let mut browser = commonfabric_core_abi::Core::default();
    let answer = browser.deliver(&reply.encode().unwrap());
    let clock = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
    let render = browser.tick(&clock);
    for reply in [&answer, &render] {
        if !reply.starts_with(b"CRAB\x01\0") {
            return Err(format!("browser: {}", reply.escape_ascii()));
        }
    }
    Ok(texts.map(|text| times(&render, text)))
}

/// Prints a result, and keeps it if it is not the expected one.
#[derive(Default)]
struct Results(Vec<String>);

impl Results {
    fn add<T: PartialEq + std::fmt::Debug>(&mut self, case: String, seen: T, expected: T) {
        let fine = seen == expected;
        let word = if fine { "fine " } else { "FAULT" };
        let line = format!("RESULT {word} {case}: {seen:?}");
        eprintln!("{line}");
        if !fine {
            self.0.push(format!("{line}, expected {expected:?}"));
        }
    }

    fn end(self) {
        assert!(self.0.is_empty(), "{:#?}", self.0);
    }
}

fn at(rooted: bool) -> &'static str {
    if rooted { "root" } else { "not root" }
}

async fn install(server: &Server, n: u8, source: &str, rooted: bool) -> (Space, PlanLock, Space) {
    let modules = [("main.tsx", source)];
    let (made, lock, space) =
        install_instance(server, n, "main.tsx", &modules, |_| [].into(), rooted).await;
    let Value::Bytes(instance) = result(&made) else {
        panic!("{made:?}")
    };
    let app = (space.0, instance.as_slice().try_into().unwrap());
    (app, lock, space)
}

const ROOMS: &str = r#"
import {pattern,handler,UI,type PatternState,type InstanceRef,type Default,type PerUser}
    from "@commonfabric/pattern-language";
type About = {title:string;topic:Default<string,"No topic">;mark:PerUser<Default<string,"No mark">>};
export const Room = pattern((s:PatternState<About>)=>({
    title:s.title, topic:s.topic,
    [UI]: <section><h2>{s.title}</h2><p>{s.topic}</p><i>{s.mark}</i></section>
}));
type Named = InstanceRef<{title:string;topic:string}>;
type Entry = {room:Named};
type State = {rooms:Default<Entry[],[]>};
const open = handler<{title:string;topic:string},State>(({title,topic},s)=>{
    const room: Named = Room({title,topic});
    s.rooms.push({room});
});
export const Page = pattern((s:PatternState<State>)=>({
    open:open(s),
    [UI]: <main>{s.rooms.map(row=><article>{row.room}<b>{row.room.topic}</b></article>)}</main>
}));
"#;

/// SIDE-289. Eight pages that list instances which their own handler makes.
#[tokio::test]
async fn a_page_lists_the_instances_that_its_handler_made() {
    const MARK: (&str, &str) = (";mark:PerUser<Default<string,\"No mark\">>", "");
    const SHOWN: (&str, &str) = ("<i>{s.mark}</i>", "");
    const READ: (&str, &str) = ("<b>{row.room.topic}</b>", "");
    let variants: [(&str, &[(&str, &str)], [usize; 3]); 8] = [
        ("as it is", &[], [1, 2, 1]),
        ("no mark", &[MARK, SHOWN], [1, 2, 0]),
        ("no read of the topic", &[READ], [1, 1, 1]),
        ("no drawing", &[("{row.room}<b>", "<b>")], [0, 1, 0]),
        (
            "only the drawing without a mark",
            &[MARK, SHOWN, READ],
            [1, 1, 0],
        ),
        (
            "a topic without a default",
            &[("topic:Default<string,\"No topic\">", "topic:string")],
            [1, 2, 1],
        ),
        (
            "a note in the page",
            &[
                (
                    "type State = {",
                    "type State = {note:Default<string,\"a note\">;",
                ),
                ("<main>", "<main><p>{s.note}</p>"),
            ],
            [1, 2, 1],
        ),
        (
            "a second export with the rooms",
            &[("open:open(s),", "open:open(s), rooms:s.rooms,")],
            [1, 2, 1],
        ),
    ];
    let mut results = Results::default();
    for rooted in [true, false] {
        for (name, changes, expected) in variants {
            let mut source = ROOMS.to_string();
            for (from, to) in changes {
                assert!(source.contains(from), "{from}");
                source = source.replace(from, to);
            }
            let dir = tempfile::tempdir().unwrap();
            let server = Server::start(dir.path(), 99).await;
            let (app, lock, _) = install(&server, 10, &source, rooted).await;
            let mut owner = server.connect(1).await;
            let texts = ["First", "Birds", "No mark"];
            let empty = painted(&server, 1, app, &lock, texts).await;
            let case = format!("289 | {} | {name}", at(rooted));
            results.add(format!("{case} | empty"), empty, Ok([0; 3]));
            let text = |value: &str| Argument::Text(value.into());
            let arguments = vec![("title", text("First")), ("topic", text("Birds"))];
            call(&mut owner, app, "open", 30, arguments).await;
            for viewer in [1, 2] {
                let shown = painted(&server, viewer, app, &lock, texts).await;
                results.add(format!("{case} | person {viewer}"), shown, Ok(expected));
            }
            drop(owner);
            server.stop().await;
        }
    }
    results.end();
}

/// A front page with a part that has a field of its own, beside a list. The case
/// of a tab's part alone also belongs to SIDE-439: only the part declares the
/// `PerSession` field, and the page is a root that the server installed.
#[tokio::test]
async fn a_page_shows_a_part_of_its_own_beside_a_list() {
    const BOARD: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type InstanceRef,type PerSession,type PerUser} from "@commonfabric/pattern-language";
type Shown = {title:string};
type State = {notes:Default<{note:InstanceRef<Shown>}[],[]>};
FORM
const add = handler<{note:InstanceRef<Shown>},State>(({note},s)=>{s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<main>BODY</main>
}));
"#;
    const NOTE: &str = r#"
import {pattern,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
export const Note = pattern((s:PatternState<{text:Default<string,"Ada">}>)=>({title:s.text,[UI]:<p>{s.text}</p>}));
"#;
    let form = |own: &str| {
        format!(
            "const Form = pattern((s:PatternState<{{own:{own}}}>)=>({{[UI]:<i>{{s.own}}</i>}}));"
        )
    };
    let kept = "Default<string,\"Kept\">";
    let tab = form(&format!("PerSession<{kept}>"));
    let person = form(&format!("PerUser<{kept}>"));
    let shared = form(kept);
    let given = form("string");
    let list = "{s.notes.map(({note})=><section>{note}</section>)}";
    let titles = "{s.notes.map(({note})=><section>{note.title}</section>)}";
    let count = "<b>{s.notes.length}</b>";
    let cases: [(&str, &str, String, [usize; 2]); 12] = [
        ("a list alone", "", list.to_owned(), [1, 0]),
        ("a tab's part alone", &tab, "<Form/>".into(), [0, 1]),
        ("a person's part alone", &person, "<Form/>".into(), [0, 1]),
        ("a shared part alone", &shared, "<Form/>".into(), [0, 1]),
        ("a tab's part, list", &tab, format!("<Form/>{list}"), [1, 1]),
        (
            "a person's part, list",
            &person,
            format!("<Form/>{list}"),
            [1, 1],
        ),
        (
            "a shared part, list",
            &shared,
            format!("<Form/>{list}"),
            [1, 1],
        ),
        (
            "list, a shared part",
            &shared,
            format!("{list}<Form/>"),
            [1, 1],
        ),
        (
            "a given part, list",
            &given,
            format!("<Form own=\"Kept\"/>{list}"),
            [1, 1],
        ),
        (
            "a tab's part, titles",
            &tab,
            format!("<Form/>{titles}"),
            [1, 1],
        ),
        (
            "a shared part, titles",
            &shared,
            format!("<Form/>{titles}"),
            [1, 1],
        ),
        (
            "a tab's part, count",
            &tab,
            format!("<Form/>{count}"),
            [0, 1],
        ),
    ];
    let mut results = Results::default();
    for rooted in [true, false] {
        for (name, form, body, expected) in &cases {
            let dir = tempfile::tempdir().unwrap();
            let server = Server::start(dir.path(), 99).await;
            let source = BOARD.replace("FORM", form).replace("BODY", body);
            let (app, lock, space) = install(&server, 10, &source, rooted).await;
            let mut owner = server.connect(1).await;
            let note = pattern(&mut owner, space, NOTE, 31).await;
            let note = instance(&mut owner, space, &note, 32, &[]).await;
            let case = format!("part | {} | {name}", at(rooted));
            let empty = painted(&server, 1, app, &lock, ["Ada", "Kept"]).await;
            results.add(format!("{case} | empty"), empty, Ok([0, expected[1]]));
            let note = vec![("note", Argument::Handle(note.1))];
            call(&mut owner, app, "add", 90, note).await;
            let shown = painted(&server, 1, app, &lock, ["Ada", "Kept"]).await;
            results.add(format!("{case} | with a note"), shown, Ok(*expected));
            drop(owner);
            server.stop().await;
        }
    }
    results.end();
}

const PROFILE: &str = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {name:Default<string,"Ada">};
const rename = handler<void,State>((_,s)=>{s.name="Grace";});
export const Page = pattern((s:PatternState<State>)=>({name:s.name, rename:rename(s)}));
"#;

const CARD: &str = r#"
import {pattern,handler,UI,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Named = InstanceRef<{name:string}>;
type State = {profile?:Named};
const add = handler<{profile:Named},State>(({profile},s)=>{s.profile=profile;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), name:s.profile?.name ?? "nobody", [UI]:<p>{s.profile?.name ?? "nobody"}</p>
}));
"#;

const PAGE: &str = r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Default} from "@commonfabric/pattern-language";
type Named = InstanceRef<{name:string}>;
type State = {cards:Default<{card:Named}[],[]>};
const add = handler<{card:Named},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), names:s.cards.map(row=>isUnavailable(row.card.name) ? "syncing" : row.card.name),
    [UI]:<main>{s.cards.map(row=><i>{isUnavailable(row.card.name) ? "syncing" : row.card.name}</i>)}</main>
}));
"#;

/// The texts that a person can see where a name belongs.
const NAMES: [&str; 4] = ["Ada", "Grace", "syncing", "nobody"];

/// What a client without a page reads from an export, after it had time to load.
async fn exported(
    server: &Server,
    viewer: u8,
    app: Space,
    lock: &PlanLock,
    name: &str,
) -> Result<[usize; 4], String> {
    let view = lock.views.active[&format!("entry#Page.{name}")];
    let mut last = Err("nothing".into());
    for _ in 0..4 {
        let mut reader = server.connect(viewer).await;
        last = match read(&mut reader, app, view, vec![], None).await {
            ServerMessage::First(first) => Ok(NAMES.map(|text| times(&first.rows, text))),
            ServerMessage::Refusal(refusal) => Err(format!("server: {:?}", refusal.reason)),
            other => Err(format!("{other:?}")),
        };
        if last.as_ref().is_ok_and(|shown| shown[0] + shown[1] > 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    last
}

/// SIDE-435. A page lists a card, and the card shows a name from a profile. Each
/// is in a space of its own, and can be the root of it.
#[tokio::test]
async fn a_page_shows_a_name_through_a_card_whichever_of_them_is_a_root() {
    let mut results = Results::default();
    for (roots, [profile, card, page]) in [
        ("none", [false; 3]),
        ("profile", [true, false, false]),
        ("card", [false, true, false]),
        ("page", [false, false, true]),
        ("card and page", [false, true, true]),
        ("all", [true; 3]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":9}"#).unwrap();
        let mut server = Server::start(dir.path(), 99).await;
        let (profile, _, profile_space) = install(&server, 12, PROFILE, profile).await;
        let (card, card_lock, _) = install(&server, 11, CARD, card).await;
        let (page, page_lock, _) = install(&server, 10, PAGE, page).await;
        let mut owner = server.connect(1).await;
        for (holder, field, target) in [(card, "profile", profile), (page, "card", card)] {
            let address = format!(
                "cf://{}/{}/cfrow1:{}",
                server.addr,
                did(&target.0),
                hex::encode(target.1)
            );
            let found = lookup_address(&mut owner, address).await;
            assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
            let target = Argument::ExternalInstance {
                space: target.0,
                instance: target.1,
            };
            let refused = send(&mut owner, holder, "add", 90, vec![(field, target)]).await;
            results.add(format!("435 | {roots} | add {field}"), refused, None);
        }
        let case = |of: &str| format!("435 | {roots} | {of}");
        let shown = exported(&server, 1, card, &card_lock, "name").await;
        results.add(case("export of the card"), shown, Ok([1, 0, 0, 0]));
        let shown = exported(&server, 1, page, &page_lock, "names").await;
        results.add(case("export of the page"), shown, Ok([1, 0, 0, 0]));
        for viewer in [1, 2] {
            let shown = painted(&server, viewer, card, &card_lock, NAMES).await;
            let of = format!("browser, the card, person {viewer}");
            results.add(case(&of), shown, Ok([1, 0, 0, 0]));
            let shown = painted(&server, viewer, page, &page_lock, NAMES).await;
            let of = format!("browser, the page, person {viewer}");
            results.add(case(&of), shown, Ok([1, 0, 0, 0]));
        }

        // An open tab follows the name through both references. It runs as a
        // task, so that a page that does not open ends only this case.
        let url = format!("ws://{}/ws", server.addr);
        let lock = page_lock.clone();
        let (ready, renamed) = tokio::sync::oneshot::channel();
        let tasks = tokio::task::LocalSet::new();
        let follows = tasks.spawn_local(async move {
            let tab = socket::authenticate_url(url, 1).await;
            let (mut tab, _) = Tab::show(tab, "the page", page, &lock).await;
            ready.send(()).unwrap();
            tab.follow("the page", vec!["Grace"]).await;
        });
        let rename = async {
            let opened = renamed.await.is_ok();
            invoke_unit(&mut owner, profile, "rename", 91).await;
            opened
        };
        let (follows, opened) = tasks
            .run_until(async { tokio::join!(follows, rename) })
            .await;
        let seen = (opened, follows.is_ok());
        results.add(case("an open tab opens, and follows"), seen, (true, true));

        // Somebody who may not read the profile sees its name nowhere.
        commit(&mut owner, profile_space, 92, SpaceVerb::Revoke(person(2))).await;
        for (of, app, lock, export) in [
            ("card", card, &card_lock, "name"),
            ("page", page, &page_lock, "names"),
        ] {
            let read = exported(&server, 2, app, lock, export).await;
            let paints = painted(&server, 2, app, lock, NAMES).await;
            eprintln!(
                "RESULT note  435 | {roots} | without access, the {of}: {read:?}, {paints:?}"
            );
            let leaks = [read, paints].map(|seen| seen.is_ok_and(|n| n[0] + n[1] > 0));
            results.add(case(&format!("the {of} leaks")), leaks, [false; 2]);
        }

        drop(owner);
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
        let shown = painted(&server, 1, page, &page_lock, NAMES).await;
        results.add(case("browser, after a restart"), shown, Ok([0, 1, 0, 0]));
        server.stop().await;
    }
    results.end();
}
