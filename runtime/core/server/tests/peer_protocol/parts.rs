//! CLIENT-41. A page whose session has the feature `parts` gets the address of
//! each instance that it shows, and opens the instance itself.

use super::{
    two_servers::{BLANK, DRAWING, DRAWN, Pair, show},
    *,
};
use commonfabric_core_abi::resolve::mount_delivery;
use commonfabric_core_client::parse_lenient;
use commonfabric_core_exec::client::views::{Opening, PartAddress};
use commonfabric_core_ir::plan::{TemplateNode, ViewId};
use commonfabric_core_protocol::session::PARTS;
use commonfabric_core_server::protocol::{
    Choice, FirstMessage, ReadOptions, Refusal, ServerMessage, SubscribeMessage, ViewWindow,
};
use futures_util::{SinkExt, StreamExt, future::join_all};
use tokio_tungstenite::tungstenite::Message;

/// A board with a private list.
const PRIVATE: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default,
    type PerUser, type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: PerUser<Confidential<Default<Entry[], []>, Own>>; note: Default<string, "none">};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
}));
"#;

/// A board with a public list that it shows if a private value is true.
const GUARDED: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default,
    type PerUser, type Confidential, type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">;
    open: PerUser<Confidential<Default<boolean, true>, Own>>};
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

/// A board whose handler makes the instances that it shows from a pattern of
/// the same source.
const MAKING: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
export const Note = pattern((_: PatternState<{}>)=>({name: "Note", [UI]: <b>made</b>}));
const make = handler<void,State>((_,s)=>{
    const profile: InstanceRef<{name: string}> = Note({});
    s.profiles.push({profile});
});
export default pattern((s: PatternState<State>)=>({
    make: make(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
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
    note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profile && <section>{s.profile}</section>}</main>
}));
"#;

/// A board that everybody sees, with references that only the owner may read.
const HIDDEN: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default,
    type Confidential} from "@commonfabric/pattern-language";
type Only = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type Added = {profile: InstanceRef<{name: string}>};
type Entry = {profile: Confidential<InstanceRef<{name: string}>, Only>};
type State = {profiles: Default<Entry[], []>; note: Default<string, "none">};
const add = handler<Added,State>(({profile},s)=>{s.profiles.push({profile});});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), note: s.note, name: s.note,
    [UI]: <main><p>{s.note}</p>{s.profiles.map(row=><section>{row.profile}</section>)}</main>
}));
"#;

/// Adds a public text editor to a page. A second engine prepares such pages.
fn editing(source: &str) -> String {
    source
        .replacen("type InstanceRef,", "type InstanceRef, type Text,", 1)
        .replacen(
            "type State = {",
            "type State = {draft: Default<Text, \"\">; ",
            1,
        )
        .replacen("<main>", "<main><cf-code-editor $value={s.draft}/>", 1)
}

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
    subscribe_with(tab, (space, instance), view, false).await
}

/// With `include_changes`, the server also draws the first screen.
async fn subscribe_with(
    tab: &mut socket::Socket,
    (space, instance): ([u8; 32], [u8; 32]),
    view: Result<ViewId, Choice>,
    include_changes: bool,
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
        include_changes,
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

    /// The home's page for `viewer`.
    async fn first(&self, viewer: u8) -> FirstMessage {
        let mut tab = tab(&self.consumer, viewer, &["base", PARTS]).await;
        let at = (self.home.space(), self.home.row());
        first(subscribe(&mut tab, at, Ok(self.page())).await)
    }

    /// The parts in the first message for `viewer` that the server also draws.
    /// The browser core gets the same screen from the message (CLIENT-59).
    async fn drawn_parts(&self, viewer: u8) -> Vec<Part> {
        let mut tab = tab(&self.consumer, viewer, &["base", PARTS]).await;
        let at = (self.home.space(), self.home.row());
        let page = first(subscribe_with(&mut tab, at, Ok(self.page()), true).await);
        assert!(page.changes.is_some());
        let parts = parts(&page);
        // The page numbers the deliveries of a core from 1.
        let page = FirstMessage { seq: 1, ..page };
        first_drawing::check(&ServerMessage::First(page).encode().unwrap());
        parts
    }

    /// The parts of the home's page for `viewer`.
    async fn parts(&self, viewer: u8) -> Vec<Part> {
        let first = self.first(viewer).await;
        // The server draws none of them.
        let ids = &first.dictionaries.identifiers;
        let drawn = mount_delivery(ids, false).unwrap();
        let parts = parts(&first);
        // A window for each application of a pattern is all that it draws.
        let applies = !self.plan.0.sub_plans.is_empty();
        assert_eq!(drawn.windows.len(), if applies { parts.len() } else { 0 });
        parts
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
    let edited = editing(DRAWING);
    join_all([DRAWING, &edited, NESTED].map(addresses)).await;
}

async fn addresses(source: &str) {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    pair.replace_home(&mut owner, 40, source).await;
    assert_eq!(pair.parts(OWNER).await, []);
    let home = pair.home.instance.clone();
    let near = pair.neighbor(&mut owner, 44, DRAWN).await;
    let far = pair.consumer.install(&mut owner, 46, DRAWN).await;
    // The page says nothing about an instance that shows no view.
    let blank = pair.neighbor(&mut owner, 50, BLANK).await;
    show(&mut owner, &home, &near, 52).await;
    show(&mut owner, &home, &far.instance, 53).await;
    show(&mut owner, &home, &blank, 54).await;
    // A page can show itself. The page that opens it stops at a cycle.
    show(&mut owner, &home, &home, 55).await;
    let mut session = pair.session(OWNER).await;
    pair.add(&mut session, 56).await;
    let all = [&near, &far.instance, &blank, &home, &pair.profile.instance];
    assert_eq!(pair.parts(OWNER).await, opened(&all), "{source}");
    assert_eq!(pair.drawn_parts(OWNER).await, opened(&all), "{source}");

    // A deleted instance keeps its address. Its own server refuses it.
    let args = json!({"instance": hex::encode(row(&near))});
    let remove = format!("{}/remove", pair.home.base);
    call(&mut owner, &remove, args, 57).await;
    assert_eq!(pair.parts(OWNER).await, opened(&all), "{source}");
    drop(owner);
    pair.stop().await;
}

/// A page that also shows a value of each instance gets this value from the server
/// of the page, whichever engine prepares the page. A part that keeps a field of
/// its own does not change that.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_gets_a_value_beside_the_address_of_an_instance() {
    let named = DRAWING.replace("{row.profile}<", "{row.profile}{row.profile.name}<");
    assert_ne!(named, DRAWING);
    let form = with_form(&named);
    let sources = [named.clone(), editing(&named), form.clone(), editing(&form)];
    join_all(sources.iter().map(|source| beside_a_value(source))).await;
}

async fn beside_a_value(source: &str) {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    pair.replace_home(&mut owner, 40, source).await;
    let near = pair.neighbor(&mut owner, 44, DRAWN).await;
    show(&mut owner, &pair.home.instance, &near, 46).await;
    let page = pair.first(OWNER).await;
    assert_eq!(parts(&page), opened(&[&near]), "{source}");
    // The server draws no instance, so the name is the value on the page.
    let name: Vec<_> = "Ada".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut texts = page.rows.windows(name.len());
    assert!(texts.any(|text| text == name), "{source}");
    drop(owner);
    pair.stop().await;
}

/// A viewer who cannot read an instance gets its address with the reference,
/// and the server that stores it refuses the subscription.
#[tokio::test(flavor = "multi_thread")]
async fn an_instance_that_a_viewer_cannot_read_keeps_its_address() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (&editing(DRAWING), 60)] {
        pair.replace_home(&mut owner, n, source).await;
        grant(&mut owner, &pair.home, READER, Role::Reader, n + 3).await;
        let far = pair.consumer.install(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, &pair.home.instance, &far.instance, n + 7).await;
        assert_eq!(
            pair.parts(READER).await,
            opened(&[&far.instance]),
            "{source}"
        );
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
    // The private list also reaches the pattern that shows each entry.
    let nested = PRIVATE
        .replace(
            "const add",
            "const Frame = pattern((s: PatternState<Entry>)=>({[UI]: <section>{s.profile}</section>}));\nconst add",
        )
        .replace("<section>{row.profile}</section>", "<Frame profile={row.profile}/>");
    let sources = [
        PRIVATE.to_owned(),
        editing(PRIVATE),
        GUARDED.to_owned(),
        editing(GUARDED),
        nested,
    ];
    let pages = sources.iter().map(|source| private_choice(source));
    join_all(pages).await;
}

async fn private_choice(source: &str) {
    use Opening::{Asks, Private};
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    pair.replace_home(&mut owner, 40, source).await;
    let home = pair.home.instance.clone();
    let quiet = pair.neighbor(&mut owner, 44, DRAWN).await;
    let room = pair.consumer.install(&mut owner, 46, ROOM).await;
    let near = pair.neighbor(&mut owner, 50, ROOM).await;
    for (shown, n) in [&quiet, &room.instance, &near].into_iter().zip(52..) {
        show(&mut owner, &home, shown, n).await;
    }
    // Only the owner reads the two spaces, and the choice is the owner's.
    let (quiet, far, near) = (&quiet, &room.instance, &near);
    let expected = marked([(Private, quiet), (Private, far), (Private, near)]);
    assert_eq!(pair.parts(OWNER).await, expected, "{source}");

    grant(&mut owner, &room, READER, Role::Reader, 60).await;
    let expected = marked([(Private, quiet), (Asks, far), (Private, near)]);
    assert_eq!(pair.parts(OWNER).await, expected, "{source}");

    grant(&mut owner, &pair.home, READER, Role::Reader, 61).await;
    let expected = marked([(Private, quiet), (Asks, far), (Asks, near)]);
    assert_eq!(pair.parts(OWNER).await, expected, "{source}");
    // A reader of the board does not see the private list.
    if source.contains("profiles: PerUser") {
        assert_eq!(pair.parts(READER).await, [], "{source}");
    }
    drop(owner);
    pair.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_asks_when_the_directory_cannot_read_the_instance_label() {
    unreadable_instance_label(PRIVATE).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_asks_when_the_editor_engine_cannot_read_the_instance_label() {
    unreadable_instance_label(&editing(PRIVATE)).await;
}

async fn unreadable_instance_label(source: &str) {
    let pair = Pair::start_with("source", source, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let quiet = pair.neighbor(&mut owner, 40, DRAWN).await;
    let broken = pair
        .neighbor(&mut owner, 44, &DRAWN.replace("Profile", "OtherProfile"))
        .await;
    let unknown = pair.neighbor(&mut owner, 48, BLANK).await;
    for (n, part) in (52..).zip([&quiet, &broken, &unknown]) {
        show(&mut owner, &pair.home.instance, part, n).await;
    }
    // One label cannot be decoded and another names a missing class.
    let data = pair.consumer.dir.path().join("directory/data");
    let file = sharded_path(&data, pair.home.space()).join("space.sqlite");
    rusqlite::Connection::open(file)
        .unwrap()
        .execute(
            "INSERT INTO instance_labels(instance, label) VALUES (?1, -1), (?2, 999999)",
            [row(&broken), row(&unknown)],
        )
        .unwrap();
    assert_eq!(
        pair.parts(OWNER).await,
        marked([
            (Opening::Private, &quiet),
            (Opening::Asks, &broken),
            (Opening::Asks, &unknown),
        ])
    );
    assert_eq!(pair.parts(READER).await, []);
    drop(owner);
    pair.stop().await;
}

/// A viewer who may not read a reference sees the rest of the page, also in a
/// session without the feature.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_reference_leaves_its_place_empty() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(HIDDEN, 40), (&editing(HIDDEN), 60)] {
        pair.replace_home(&mut owner, n, source).await;
        grant(&mut owner, &pair.home, READER, Role::Reader, n + 3).await;
        let near = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        show(&mut owner, &pair.home.instance, &near, n + 6).await;
        let expected = marked([(Opening::Private, &near)]);
        assert_eq!(pair.parts(OWNER).await, expected, "{source}");
        assert_eq!(pair.parts(READER).await, [], "{source}");
        for (viewer, windows, undrawn) in [(OWNER, 1, 0), (READER, 0, 1)] {
            let mut tab = tab(&pair.consumer, viewer, &["base"]).await;
            let at = (pair.home.space(), pair.home.row());
            let first = first(subscribe(&mut tab, at, Ok(pair.page())).await);
            let ids = &first.dictionaries.identifiers;
            let drawn = mount_delivery(ids, false).unwrap();
            assert_eq!(drawn.windows.len(), windows, "{viewer} {source}");
            // The list of the empty places starts with a mark.
            let mark = (u32::MAX - 3).to_le_bytes();
            let at = ids.windows(4).position(|bytes| bytes == mark);
            let places = at.map_or(0, |at| ids[at + 4]);
            assert_eq!(places, undrawn, "{viewer} {source}");
        }
    }
    drop(owner);
    pair.stop().await;
}

/// The server draws an instance for the person who may read the reference to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_reference_is_drawn_for_its_reader() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    pair.replace_home(&mut owner, 40, PRIVATE).await;
    let near = pair.neighbor(&mut owner, 44, DRAWN).await;
    show(&mut owner, &pair.home.instance, &near, 46).await;
    pair.draws(&[&near]).await;
    drop(owner);
    pair.stop().await;
}

/// A page that a private value chose shows a room. The page that opens it says
/// so, and its server does not let the room open by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_reaches_the_rooms_inside_a_part() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (&editing(DRAWING), 70)] {
        pair.replace_home(&mut owner, n, source).await;
        grant(&mut owner, &pair.home, READER, Role::Reader, n + 3).await;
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

/// Waits for an update of the open page that holds `part`.
async fn updated(tab: &mut socket::Socket, (opening, instance): (Opening, &Address)) {
    let wanted = path(&instance.to_string());
    let holds = |delta: &[u8]| {
        (1..delta.len()).any(|at| {
            let text = delta[at..].strip_prefix(b"cf://");
            // The flag is before the address, and the authority is its start.
            let path = text.and_then(|text| text.splitn(2, |b| *b == b'/').nth(1));
            delta[at - 1] == opening as u8
                && path.is_some_and(|path| path.starts_with(wanted.as_bytes()))
        })
    };
    let arrived = async {
        loop {
            let Message::Binary(bytes) = tab.next().await.unwrap().unwrap() else {
                continue;
            };
            // The tab also hears of its instances, which it did not ask for.
            let Ok(ServerMessage::Frame(frame)) = ServerMessage::decode(&bytes) else {
                continue;
            };
            if frame.deltas.iter().any(|d| holds(&d.delta)) {
                return;
            }
        }
    };
    timeout(LIMIT, arrived).await.unwrap();
}

/// A change of the members of a room reaches a page that shows the room, also
/// if nothing in the space of the page changes.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_learns_who_can_see_who_opens_a_room() {
    for source in [PRIVATE, &editing(PRIVATE)] {
        let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
        let mut owner = pair.consumer.client(OWNER).await;
        pair.replace_home(&mut owner, 40, source).await;
        let room = pair.consumer.install(&mut owner, 46, ROOM).await;
        show(&mut owner, &pair.home.instance, &room.instance, 52).await;
        let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
        let at = (pair.home.space(), pair.home.row());
        let page = first(subscribe(&mut tab, at, Ok(pair.page())).await);
        let private = marked([(Opening::Private, &room.instance)]);
        assert_eq!(parts(&page), private, "{source}");

        grant(&mut owner, &room, READER, Role::Reader, 60).await;
        updated(&mut tab, (Opening::Asks, &room.instance)).await;
        drop(owner);
        pair.stop().await;
    }
}

/// An open page gets the address of an instance that is added later.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_gets_the_address_of_a_new_instance() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    for (source, n) in [(DRAWING, 40), (&editing(DRAWING), 70)] {
        pair.replace_home(&mut owner, n, source).await;
        // The space closes the sessions of its editors when it gets a pattern.
        let near = pair.neighbor(&mut owner, n + 4, DRAWN).await;
        let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
        let at = (pair.home.space(), pair.home.row());
        first(subscribe(&mut tab, at, Ok(pair.page())).await);
        show(&mut owner, &pair.home.instance, &near, n + 6).await;
        updated(&mut tab, (Opening::Public, &near)).await;
    }
    drop(owner);
    pair.stop().await;
}

/// `MAKING` with a list that only its owner reads.
fn making_privately() -> String {
    MAKING
        .replace(
            "type Default}",
            "type Default, type PerUser, type Confidential, type CurrentPrincipal}",
        )
        .replace(
            "type Entry",
            "type Own = readonly [{type: \"https://commonfabric.org/cfc/atom/User\"; subject: CurrentPrincipal}];\ntype Entry",
        )
        .replace(
            "profiles: Default<Entry[], []>",
            "profiles: PerUser<Confidential<Default<Entry[], []>, Own>>",
        )
}

/// `source` with a part that keeps a field, so that the browser draws the parts.
fn with_form(source: &str) -> String {
    source
        .replace("type Default}", "type Default, type PerSession}")
        .replace(
            "type State",
            "const Form = pattern((s: PatternState<{draft: PerSession<Default<string, \"\">>}>)=>({[UI]: <i>{s.draft}</i>}));\ntype State",
        )
        .replace("<main>", "<main><Form/>")
}

/// A page gets the address of an instance that its handler made, and a
/// subscription to that address opens it. A part with a field of its own does
/// not change that.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_gets_the_address_of_an_instance_that_a_handler_made() {
    let form = with_form(MAKING);
    let sources = [
        MAKING.to_owned(),
        editing(MAKING),
        form.clone(),
        editing(&form),
    ];
    join_all(sources.iter().map(|source| made(source))).await;
}

async fn made(source: &str) {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    pair.replace_home(&mut owner, 40, source).await;
    let home = pair.home.instance.to_string();
    call(&mut owner, &format!("{home}/make"), json!({}), 44).await;
    let mut page = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
    let at = (pair.home.space(), pair.home.row());
    let shown = subscribe(&mut page, at, Ok(pair.page())).await;
    let ServerMessage::First(shown) = shown else {
        panic!("{shown:?}: {source}")
    };
    // The browser draws a part that keeps a field.
    let drawn = mount_delivery(&shown.dictionaries.identifiers, false).unwrap();
    assert!(drawn.windows.is_empty(), "{source}");
    let parts = parts(&shown);
    let [(Opening::Public, path)] = parts.as_slice() else {
        panic!("{parts:?}: {source}")
    };
    let authority = &home[..home.len() - self::path(&home).len()];
    let note = parse_lenient(&format!("{authority}{path}"), None).unwrap();
    let mut tab = tab(&pair.consumer, OWNER, &["base", PARTS]).await;
    let at = (pair.home.space(), row(&note));
    let opened = subscribe(&mut tab, at, Err(Choice::Public)).await;
    assert!(
        matches!(opened, ServerMessage::First(_)),
        "{opened:?}: {source}"
    );
    drop(owner);
    pair.stop().await;
}

/// A private value that chose an instance which a handler made keeps it closed
/// only if the instance shows who is present.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_choice_opens_a_made_instance_that_shows_nobody() {
    let quiet = making_privately();
    let room = quiet
        .replace("type Default,", "type Default, present, type Presence,")
        .replace(
            "(_: PatternState<{}>)=>({name: \"Note\", [UI]: <b>made</b>})",
            "(s: PatternState<{pointer: Presence<number>}>)=>({name: \"Room\", [UI]: <b>{present(s.pointer).map(e=><i>{e.value}</i>)}</b>})",
        );
    assert!(room.contains("present(s.pointer)"));
    let sources = [
        (quiet.clone(), Opening::Private),
        (editing(&quiet), Opening::Private),
        (room.clone(), Opening::Asks),
        (editing(&room), Opening::Asks),
    ];
    let pages = sources.iter().map(|(source, opening)| async move {
        let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
        let mut owner = pair.consumer.client(OWNER).await;
        pair.replace_home(&mut owner, 40, source).await;
        grant(&mut owner, &pair.home, READER, Role::Reader, 43).await;
        let make = format!("{}/make", pair.home.instance);
        call(&mut owner, &make, json!({}), 44).await;
        let parts = parts(&pair.first(OWNER).await);
        assert_eq!(parts.len(), 1, "{source}");
        assert_eq!(parts[0].0, *opening, "{source}");
        drop(owner);
        pair.stop().await;
    });
    join_all(pages).await;
}

/// The space of the page has no record of a reference from the person's home.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_gets_the_address_of_an_instance_from_the_home() {
    let mut pair = Pair::start_with("source", DRAWING, DRAWN).await;
    let mut owner = pair.consumer.client(OWNER).await;
    let home = pair.install_root(&mut owner, 40, OFFERING, true).await;
    let far = pair.consumer.install(&mut owner, 50, DRAWN).await;
    show(&mut owner, &home.instance, &far.instance, 53).await;
    let editor = editing(WISHING);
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
    let mut other = self::tab(&pair.consumer, OWNER, &["base", PARTS]).await;
    let by_view = first(subscribe(&mut other, at, Ok(pair.page())).await);
    assert_eq!(by_name.rows, by_view.rows);
    // `first` states the view after the plan that it belongs to.
    let ids = by_name.dictionaries.identifiers;
    let plan = pair.plan.1.0;
    let at = ids.windows(32).position(|bytes| bytes == plan).unwrap() + 32;
    assert_eq!(ids[at..at + 4], pair.page().0.to_le_bytes());
    for (at, expected) in [
        ((pair.home.space(), row(&blank)), Refusal::NoView),
        ((pair.home.space(), [7; 32]), Refusal::NotFound),
        (
            (pair.profile.space(), pair.profile.row()),
            Refusal::NotSupported,
        ),
    ] {
        let reply = subscribe(&mut tab, at, Err(Choice::Public)).await;
        assert!(
            matches!(&reply, ServerMessage::Refusal(r) if r.reason == expected),
            "{reply:?}"
        );
    }
    drop(owner);
    pair.stop().await;
}
