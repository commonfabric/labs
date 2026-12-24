//! CLIENT-41. A page whose session has the feature `parts` gets the address of
//! each instance that it shows, and opens the instance itself.

use super::{
    two_servers::{BLANK, DRAWING, DRAWN, Pair, WRITING, show},
    *,
};
use commonfabric_core_abi::resolve::mount_delivery;
use commonfabric_core_exec::client::views::{Opening, PartAddress};
use commonfabric_core_ir::plan::{TemplateNode, ViewId};
use commonfabric_core_protocol::session::PARTS;
use commonfabric_core_server::protocol::{
    Choice, FirstMessage, ReadOptions, Refusal, ServerMessage, SubscribeMessage, ViewWindow,
};
use futures_util::SinkExt;
use tokio_tungstenite::tungstenite::Message;

/// A board with a private list.
const PRIVATE: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default,
    type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Confidential<Default<Entry[], []>, Own>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
}));
"#;

/// A board with a public list that it shows if a private value is true.
const GUARDED: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default,
    type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">;
    open: Confidential<Default<boolean, true>, Own>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.open &&
        <div>{s.profiles.map(row=><section>{row.profile}</section>)}</div>}</main>
}));
"#;

/// A room that shows who is present.
const ROOM: &str = r#"
import {pattern, present, UI, type PatternState, type Presence, type Default}
    from "@commonfabric/pattern-language";
type State = {name: Default<string,"Room">; pointer: Presence<number>};
export const Room = pattern((s: PatternState<State>)=>({
    name: s.name, [UI]: <b>{s.name}{present(s.pointer).map(e=><i>{e.value}</i>)}</b>
}));
"#;

/// A board that shows each instance with a pattern of its own.
const NESTED: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const Frame = pattern((s: PatternState<Entry>)=>({[UI]: <section>{s.profile}</section>}));
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><Frame profile={row.profile}/>)}</main>
}));
"#;

/// The root of a person's home, which offers the first profile that it lists.
const OFFERING: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), profile: s.profiles.at(0)?.profile
}));
"#;

/// A page that shows the profile from the person's home.
const WISHING: &str = r#"
import {pattern, UI, type PatternState, type InstanceRef, type Default, type Wish}
    from "@commonfabric/pattern-language";
type State = {note: Default<string, "none">;
    profile?: Wish<InstanceRef<{name: string}>, "home", "profile">};
export const Home = pattern((s: PatternState<State>)=>({
    note: s.note, name: s.note, [UI]: <main><p>{s.note}</p><section>{s.profile}</section></main>
}));
"#;

/// One tab of `viewer` on `host`.
async fn tab(host: &Host, viewer: u8, features: &[&str]) -> socket::Socket {
    let url = format!("ws://localhost:{}/ws", host.addr.port());
    let features = features.iter().map(|f| (*f).to_owned()).collect();
    let opened = socket::open_with_features(url, viewer, socket::browser(), None, features);
    opened.await.0
}

async fn subscribe(
    tab: &mut socket::Socket,
    (space, instance): ([u8; 32], [u8; 32]),
    view: Result<ViewId, Choice>,
) -> ServerMessage {
    let request = SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: space.to_vec(),
        instance: instance.to_vec(),
        view: view.map_or(0, |view| view.0),
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    };
    let options = ReadOptions {
        page: view.err(),
        ..Default::default()
    };
    let bytes = request.encode_read(&options).unwrap();
    loop {
        let message = Message::Binary(bytes.clone().into());
        tab.send(message).await.unwrap();
        match socket::receive(tab).await {
            // A space that the page reads is in use.
            ServerMessage::Refusal(refusal) if matches!(refusal.reason, Refusal::Busy { .. }) => {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            reply => return reply,
        }
    }
}

fn first(reply: ServerMessage) -> FirstMessage {
    match reply {
        ServerMessage::First(first) => first,
        other => panic!("No page: {other:?}"),
    }
}

/// What the page may do with a part, and its address without the authority.
type Part = (Opening, String);

/// The parts in one delivery, in the order of their address. A pattern that the
/// page applies has its rows in the identifiers.
fn parts(delivery: &FirstMessage) -> Vec<Part> {
    let mut found = vec![];
    for bytes in [&delivery.rows, &delivery.dictionaries.identifiers] {
        for at in 0..bytes.len() {
            if !bytes[at..].starts_with(b"cf://") {
                continue;
            }
            // Before it are its length and the flag.
            let length = u32::from_le_bytes(bytes[at - 5..at - 1].try_into().unwrap());
            let end = at - 1 + length as usize;
            let part = PartAddress::decode(&bytes[at - 1..end]).unwrap();
            found.push((part.opening, path(&part.address)));
        }
    }
    sorted(found)
}

fn sorted(mut parts: Vec<Part>) -> Vec<Part> {
    parts.sort_by(|a, b| a.1.cmp(&b.1));
    parts
}

fn path(address: &str) -> String {
    let (_, path) = address
        .strip_prefix("cf://")
        .unwrap()
        .split_once('/')
        .unwrap();
    path.to_owned()
}

fn row(instance: &Address) -> [u8; 32] {
    match instance.entity() {
        Some(Entity::Row(row)) => *row,
        _ => panic!("{instance}"),
    }
}

impl Pair {
    fn page(&self) -> ViewId {
        let mut templates = self.plan.0.templates.values();
        let page = templates.find(|template| {
            matches!(&template.root, TemplateNode::Element { tag, .. } if *tag == "main".into())
        });
        page.unwrap().view
    }

    /// The parts of the home's page for `viewer`.
    async fn parts(&self, viewer: u8) -> Vec<Part> {
        let mut tab = tab(&self.consumer, viewer, &["base", PARTS]).await;
        let at = (self.home.space(), self.home.row());
        let first = first(subscribe(&mut tab, at, Ok(self.page())).await);
        // The server draws none of them.
        let ids = &first.dictionaries.identifiers;
        let drawn = mount_delivery(ids, false).unwrap();
        let parts = parts(&first);
        // A window for each application of a pattern is all that it draws.
        let applies = !self.plan.0.sub_plans.is_empty();
        assert_eq!(drawn.windows.len(), if applies { parts.len() } else { 0 });
        parts
    }

    async fn replace_home(&mut self, owner: &mut Client, n: u8, source: &str) {
        self.home = self.consumer.install(owner, n, source).await;
        self.plan = two_servers::plan_of(&self.consumer, &self.home).await;
    }
}

fn marked<const N: usize>(parts: [(Opening, &Address); N]) -> Vec<Part> {
    let part = |(opening, at): (_, &Address)| (opening, path(&at.to_string()));
    sorted(parts.into_iter().map(part).collect())
}

fn opened(instances: &[&Address]) -> Vec<Part> {
    let part = |at: &&Address| (Opening::Public, path(&at.to_string()));
    sorted(instances.iter().map(part).collect())
}

/// Both engines that prepare pages, and a pattern that shows each instance with
/// another pattern, name instances of every place.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_gets_the_addresses_of_the_instances_it_shows() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (WRITING, 70), (NESTED, 100)] {
        pair.replace_home(&mut owner, n, source).await;
        assert_eq!(pair.parts(OWNER).await, []);
        let home = pair.home.instance.clone();
        let near = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        let far = pair.consumer.install(&mut owner, n + 6, DRAWN).await;
        // The page says nothing about an instance that shows no view.
        let blank = pair.neighbor(&mut owner, n + 10, BLANK).await;
        show(&mut owner, &home, &near, n + 12).await;
        show(&mut owner, &home, &far.instance, n + 13).await;
        show(&mut owner, &home, &blank, n + 14).await;
        // A page can show itself. The page that opens it stops at a cycle.
        show(&mut owner, &home, &home, n + 15).await;
        let mut session = pair.session(OWNER).await;
        pair.add(&mut session, n + 16).await;
        let all = [&near, &far.instance, &blank, &home, &pair.profile.instance];
        assert_eq!(pair.parts(OWNER).await, opened(&all), "{source}");

        // A deleted instance keeps its address. Its own server refuses it.
        let args = json!({"instance": hex::encode(row(&near))});
        let remove = format!("{}/remove", pair.home.base);
        call(&mut owner, &remove, args, n + 17).await;
        assert_eq!(pair.parts(OWNER).await, opened(&all), "{source}");
    }
    drop(owner);
    pair.stop().await;
}

/// A viewer who cannot read an instance gets its address with the reference,
/// and the server that stores it refuses the subscription.
#[tokio::test(flavor = "multi_thread")]
async fn an_instance_that_a_viewer_cannot_read_keeps_its_address() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (WRITING, 60)] {
        pair.replace_home(&mut owner, n, source).await;
        grant(&mut owner, &pair.home, READER, n + 3).await;
        let far = pair.consumer.install(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, &pair.home.instance, &far.instance, n + 7).await;
        assert_eq!(pair.parts(READER).await, opened(&[&far.instance]));
        let mut tab = tab(&pair.consumer, READER, &["base", PARTS]).await;
        let at = (far.space(), far.row());
        let reply = subscribe(&mut tab, at, Err(Choice::Public)).await;
        assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    }
    drop(owner);
    pair.stop().await;
}

/// The members of a room see who opens it. A page whose private value chose the
/// room asks the person first. The same page opens an instance that shows
/// nobody.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_does_not_open_a_room_by_itself() {
    use Opening::{Asks, Private};
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    // The second engine prepares the page of a pattern with a text editor.
    let editor = |source: &str| {
        source
            .replace("type Confidential,", "type Confidential, type Text,")
            .replace(
                "type State = {",
                "type State = {draft: Default<Text, \"\">; ",
            )
            .replace("<main>", "<main><cf-code-editor $value={s.draft}/>")
    };
    // The private list also reaches the pattern that shows each entry.
    let nested = PRIVATE
        .replace(
            "const add",
            "const Frame = pattern((s: PatternState<Entry>)=>({[UI]: <section>{s.profile}</section>}));\nconst add",
        )
        .replace("<section>{row.profile}</section>", "<Frame profile={row.profile}/>");
    let sources = [
        PRIVATE.to_owned(),
        editor(PRIVATE),
        GUARDED.to_owned(),
        editor(GUARDED),
        nested,
    ];
    for (source, n) in sources.iter().zip((40..).step_by(30)) {
        pair.replace_home(&mut owner, n, source).await;
        let home = pair.home.instance.clone();
        let quiet = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        let room = pair.consumer.install(&mut owner, n + 6, ROOM).await;
        let near = pair.neighbor(&mut owner, n + 10, ROOM).await;
        for (shown, n) in [&quiet, &room.instance, &near].into_iter().zip(n + 12..) {
            show(&mut owner, &home, shown, n).await;
        }
        // Only the owner reads the two spaces, and the choice is the owner's.
        let (quiet, far, near) = (&quiet, &room.instance, &near);
        let expected = marked([(Private, quiet), (Private, far), (Private, near)]);
        assert_eq!(pair.parts(OWNER).await, expected, "{source}");

        grant(&mut owner, &room, READER, n + 20).await;
        let expected = marked([(Private, quiet), (Asks, far), (Private, near)]);
        assert_eq!(pair.parts(OWNER).await, expected, "{source}");

        grant(&mut owner, &pair.home, READER, n + 21).await;
        let expected = marked([(Private, quiet), (Asks, far), (Asks, near)]);
        assert_eq!(pair.parts(OWNER).await, expected, "{source}");
        // A reader of the board does not see the private list.
        if source.contains("profiles: Confidential") {
            assert_eq!(pair.parts(READER).await, [], "{source}");
        }
    }
    drop(owner);
    pair.stop().await;
}

/// A page that a private value chose shows a room. The page that opens it says
/// so, and its server does not let the room open by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_reaches_the_rooms_inside_a_part() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (WRITING, 70)] {
        pair.replace_home(&mut owner, n, source).await;
        grant(&mut owner, &pair.home, READER, n + 3).await;
        let quiet = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        let room = pair.neighbor(&mut owner, n + 6, ROOM).await;
        for (shown, n) in [&quiet, &room].into_iter().zip(n + 8..) {
            show(&mut owner, &pair.home.instance, shown, n).await;
        }
        let at = (pair.home.space(), pair.home.row());
        for (choice, expected) in [
            (Choice::Public, opened(&[&quiet, &room])),
            (
                Choice::Private,
                marked([(Opening::Private, &quiet), (Opening::Asks, &room)]),
            ),
        ] {
            let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
            let first = first(subscribe(&mut tab, at, Err(choice)).await);
            assert_eq!(parts(&first), expected, "{choice:?} {source}");
        }
    }
    drop(owner);
    pair.stop().await;
}

/// An open page gets the address of an instance that is added later.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_gets_the_address_of_a_new_instance() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (WRITING, 70)] {
        pair.replace_home(&mut owner, n, source).await;
        let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
        let at = (pair.home.space(), pair.home.row());
        first(subscribe(&mut tab, at, Ok(pair.page())).await);
        let near = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, &pair.home.instance, &near, n + 6).await;
        let wanted = path(&near.to_string());
        let arrived = async {
            loop {
                let ServerMessage::Frame(frame) = socket::receive(&mut tab).await else {
                    continue;
                };
                let mut deltas = frame.deltas.iter();
                if deltas.any(|d| {
                    let text = String::from_utf8_lossy(&d.delta);
                    text.contains(&wanted)
                }) {
                    return;
                }
            }
        };
        timeout(LIMIT, arrived).await.unwrap();
    }
    drop(owner);
    pair.stop().await;
}

/// The space of the page has no record of a reference from the person's home.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_gets_the_address_of_an_instance_from_the_home() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = pair.install_root(&mut owner, 40, OFFERING, true).await;
    let far = pair.consumer.install(&mut owner, 50, DRAWN).await;
    show(&mut owner, &home.instance, &far.instance, 53).await;
    let editor = WISHING
        .replace("type Wish}", "type Wish, type Text}")
        .replace(
            "type State = {",
            "type State = {draft: Default<Text, \"\">; ",
        )
        .replace("<main>", "<main><cf-code-editor $value={s.draft}/>");
    for (source, n) in [(WISHING, 60), (&editor, 70)] {
        pair.replace_home(&mut owner, n, source).await;
        let parts = pair.parts(OWNER).await;
        let paths: Vec<_> = parts.into_iter().map(|(_, path)| path).collect();
        assert_eq!(paths, [path(&far.instance.to_string())], "{source}");
    }
    drop(owner);
    pair.stop().await;
}

/// A page subscribes to an instance without a view number, and the server says
/// which view it chose.
#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_to_the_page_of_an_instance_gets_its_view() {
    let pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let blank = pair.neighbor(&mut owner, 40, BLANK).await;
    let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
    let at = (pair.home.space(), pair.home.row());
    assert_ne!(pair.page(), ViewId(0));
    let by_name = first(subscribe(&mut tab, at, Err(Choice::Public)).await);
    let by_view = first(subscribe(&mut tab, at, Ok(pair.page())).await);
    assert_eq!(by_name.rows, by_view.rows);
    // `first` states the view after the plan that it belongs to.
    let ids = by_name.dictionaries.identifiers;
    let plan = pair.plan.1.0;
    let at = ids.windows(32).position(|bytes| bytes == plan).unwrap() + 32;
    assert_eq!(ids[at..at + 4], pair.page().0.to_le_bytes());
    // An instance without a page, and one that does not exist.
    for instance in [row(&blank), [7; 32]] {
        let reply = subscribe(&mut tab, (pair.home.space(), instance), Err(Choice::Public)).await;
        assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    }
    drop(owner);
    pair.stop().await;
}
