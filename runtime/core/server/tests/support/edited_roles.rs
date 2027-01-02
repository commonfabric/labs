//! Who reads the values for a role after somebody changes its people.

use std::{collections::BTreeMap, time::Duration};

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::describe::Type;
use commonfabric_core_store::{binding::Store, labels::LabelStore};

use super::{
    cross_space_verbs::{described, holds},
    instance_bindings::{
        address, bind_input, database, instance, open, open_view, owned_page, pattern,
        private_space, removes, text,
    },
    roles::{agent, agent_with},
    *,
};

/// The bakers can change in a handler, and whoever may administer the instance
/// can give it other ones.
const BAKERY: &str = r#"
import {handler, pattern, searchText, UI, type Confidential, type Default, type PatternState,
    type Principal, type UserRole} from "@commonfabric/pattern-language";
type Bakers = readonly [UserRole<"bakers">];
type State = {
    bakers: Principal[];
    notes: Default<{text: Confidential<string, Bakers>}[], []>;
    recipes: Confidential<Default<{text: string}[], []>, Bakers>;
};
const first = handler<void, State>((_, s) => {
    s.notes.push({text: "the first note"}); s.recipes.push({text: "the first note"});
});
const second = handler<void, State>((_, s) => { s.notes.push({text: "the second note"}); });
const later = handler<void, State>((_, s) => {
    s.notes.push({text: "the later note"}); s.recipes.push({text: "the later note"});
});
const join = handler<void, State>((_, s, {issuer}) => { s.bakers = [...s.bakers, issuer]; });
const alone = handler<void, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
const nobody = handler<void, State>((_, s) => { s.bakers = []; });
const bake = handler<{recipe: Confidential<string, Bakers>}, State>(({recipe}, s) => {
    s.recipes.push({text: s.bakers.length === 1 ? "too late" : recipe});
});
const goodbye = handler<{text: string}, State>(({text}, s, {issuer}) => {
    s.bakers = s.bakers.filter(baker => baker !== issuer);
    s.notes.push({text});
});
export const Page = pattern((s: PatternState<State>) => ({
    first: first(s), second: second(s), later: later(s), join: join(s), alone: alone(s),
    nobody: nobody(s), bake: bake(s), goodbye: goodbye(s),
    size: s.bakers.length === 0 ? "no baker" : s.bakers.length === 1 ? "one baker"
        : s.bakers.length === 2 ? "two bakers" : "three bakers",
    shown: s.notes.map(note => note.text).join(" "),
    open: "open text",
    baked: s.recipes.map(recipe => recipe.text).join(" "),
    found: searchText(s.recipes, "note", {fields: recipe => [recipe.text]})
        .map(hit => hit.row.text),
    [UI]: <div>{s.notes.map(note => <p>{note.text}</p>)}</div>
}));
"#;

const ANA: u8 = 1;
const BEN: u8 = 2;
const CARL: u8 = 3;
const DAN: u8 = 4;

const FIRST: &str = "the first note";
const LATER: &str = "the later note";
/// What a page of another instance shows in place of notes that its viewer may not
/// read.
const HIDDEN: &str = "a secret";

/// Everywhere that a person can get a note: a new page, an export, a single read
/// and a search.
const EVERYWHERE: [bool; 4] = [true; 4];
const NOWHERE: [bool; 4] = [false; 4];

fn people(who: &[u8]) -> Value {
    Value::Array(who.iter().map(|&n| Some(text(&did(&id(n))))).collect())
}

async fn once(reader: &mut Socket, app: Space, page: &PlanLock, view: &str) -> Vec<u8> {
    let view = page.views.active[&format!("entry#Page.{view}")];
    read_bytes(reader, app, view, vec![], None).await
}

/// Where one person gets a note.
async fn gets(server: &Server, who: u8, app: Space, page: &PlanLock, note: &str) -> [bool; 4] {
    let shown = page.views.active["entry#Page.shown"];
    let mut reader = server.connect(who).await;
    let read = once(&mut reader, app, page, "shown").await;
    let found = once(&mut reader, app, page, "found").await;
    let mut reader = server.connect(who).await;
    let export = open_view(&mut reader, subscription(app.0, app.1, shown))
        .await
        .encode()
        .unwrap();
    let reply = open(server, who, app, page).await.encode().unwrap();
    [&reply, &export, &read, &found].map(|bytes| holds(bytes, note))
}

/// A page that stays open.
async fn stay(server: &Server, who: u8, app: Space, page: &PlanLock) -> Socket {
    let view = page.views.active["entry#Page.[UI]"];
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), who).await;
    let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
    assert!(matches!(reply, ServerMessage::First(_)), "{who}: {reply:?}");
    tab
}

/// Whether an open page gets some words.
async fn gets_words(tab: &mut Socket, words: &str) -> bool {
    while let Ok(Some(Ok(message))) = timeout(LIMIT, tab.next()).await {
        if let Message::Binary(frame) = message
            && holds(&frame, words)
        {
            return true;
        }
    }
    false
}

/// A request for the page of an instance, as one of several that a connection has.
fn page_request(app: Space, page: &PlanLock, sub_id: u32) -> Vec<u8> {
    ClientMessage::Subscribe(SubscribeMessage {
        sub_id,
        request_id: 9,
        space: app.0.to_vec(),
        instance: app.1.to_vec(),
        view: page.views.active["entry#Page.[UI]"],
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 20,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    })
    .encode()
    .unwrap()
}

/// How many updates a connection gets until one has these words.
async fn updates_until(tab: &mut Socket, words: &str) -> usize {
    let mut updates = 0;
    while let Ok(Some(Ok(message))) = timeout(LIMIT, tab.next()).await {
        if let Message::Binary(frame) = message {
            updates += 1;
            if holds(&frame, words) {
                return updates;
            }
        }
    }
    panic!("No update with {words:?} after {updates}")
}

/// Whether an open page loses its notes, because it ends or because the server takes
/// them away.
async fn loses(tab: &mut Socket) -> bool {
    while let Ok(Some(Ok(message))) = timeout(LIMIT, tab.next()).await {
        let Message::Binary(bytes) = message else {
            continue;
        };
        if let ServerMessage::Refusal(_) = ServerMessage::decode(&bytes).unwrap() {
            return true;
        }
        let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
        if !ended.is_empty() || frame.deltas.iter().any(|d| removes(&d.delta)) {
            return true;
        }
    }
    false
}

/// Everything that an open page receives until it hears nothing for a second.
async fn received(tab: &mut Socket) -> Vec<u8> {
    let mut bytes = vec![];
    while let Ok(Some(Ok(message))) = timeout(Duration::from_secs(1), tab.next()).await {
        if let Message::Binary(frame) = message {
            bytes.extend_from_slice(&frame);
        }
    }
    bytes
}

/// Lets the other people write in the space.
async fn admit(owner: &mut Socket, space: Space) {
    for member in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(owner, space, 100 + member, grant).await;
    }
}

/// Runs a verb that takes one text.
async fn send(socket: &mut Socket, app: Space, name: &str, words: &str, nonce: u8) -> Outcome {
    let message = words_event(socket, app, name, words, nonce).await;
    let mut reply = invoke(socket, message).await;
    reply.outcomes.remove(0).kind
}

async fn words_event(
    socket: &mut Socket,
    app: Space,
    name: &str,
    words: &str,
    nonce: u8,
) -> EventMessage {
    let shape = described(socket, app).await;
    let verb = shape.exports.iter().find(|e| e.name == name).unwrap();
    let Some(Type::Record(fields)) = &verb.event else {
        panic!("{verb:?}")
    };
    let words = arguments(&[(fields[0].id, text(words))].into()).unwrap();
    let mut message = event(app, nonce, SpaceVerbId::Leave, words, None);
    message.handler = verb.id;
    message.plan = Some(shape.plan_hash.0);
    message
}

/// Sends an event from an open page, without waiting for the answer.
pub(super) async fn press(tab: &mut Socket, event: &EventMessage) {
    let event = ClientMessage::Event(event.clone()).encode().unwrap();
    tab.send(Message::Binary(event.into())).await.unwrap();
}

/// What became of an event that an open page sent.
pub(super) async fn answer(tab: &mut Socket, event: &EventMessage) -> Outcome {
    while let Ok(Some(Ok(message))) = timeout(LIMIT, tab.next()).await {
        if let Message::Binary(bytes) = message
            && let Ok((frame, _)) = FrameMessage::decode_batch(&bytes)
        {
            let mut outcomes = frame.outcomes.into_iter();
            if let Some(found) = outcomes.find(|o| o.client_event_id == event.client_event_id) {
                return found.kind;
            }
        }
    }
    panic!("No answer to {:?}", event.client_event_id)
}

/// Whether the answer to an event says that it changed something.
fn committed(answer: &Outcome) -> bool {
    match answer {
        Outcome::Receipt(receipt) => matches!(receipt.disposition, Disposition::Committed { .. }),
        other => matches!(other, Outcome::Committed { .. }),
    }
}

/// Changes the bakers in a handler of the instance or in its binding.
#[derive(Clone, Copy, Debug)]
enum Change {
    Handler,
    Binding,
}

async fn check(change: Change) {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let bakers = page.exports.active["input:entry#Page.bakers"];
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;

    let mut results = vec![];
    let ben = gets(&server, BEN, app, &page, FIRST).await;
    results.push(("Ben, a baker", ben, EVERYWHERE));
    let carl = gets(&server, CARL, app, &page, FIRST).await;
    results.push(("Carl, before joining", carl, NOWHERE));

    let mut bens_page = stay(&server, BEN, app, &page).await;
    // A subscription to one export, as `cf follow` has it.
    let mut bens_follow = server.connect(BEN).await;
    let shown = page.views.active["entry#Page.shown"];
    let first = open_view(&mut bens_follow, subscription(app.0, app.1, shown)).await;
    assert!(holds(&first.encode().unwrap(), FIRST));
    match change {
        Change::Handler => {
            let mut carl = server.connect(CARL).await;
            invoke_unit(&mut carl, app, "join", 23).await;
        }
        Change::Binding => {
            let all = people(&[ANA, BEN, CARL]);
            bind_input(&mut ana, space, app.1, bakers, 23, all).await;
        }
    }
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "three bakers"), "{change:?}");
    let carl = gets(&server, CARL, app, &page, FIRST).await;
    results.push(("Carl, after joining", carl, EVERYWHERE));
    let mut carls_page = stay(&server, CARL, app, &page).await;

    // The page of a baker goes on when another one joins.
    invoke_unit(&mut ana, app, "second", 24).await;
    let shown = gets_words(&mut bens_page, "the second note").await;
    results.push(("Ben's open page, a baker", [shown; 4], EVERYWHERE));
    let shown = gets_words(&mut bens_follow, "the second note").await;
    results.push(("What Ben follows, a baker", [shown; 4], EVERYWHERE));
    let shown = gets_words(&mut carls_page, "the second note").await;
    results.push(("Carl's open page, a baker", [shown; 4], EVERYWHERE));

    // Only the bakers may send this event.
    let mut ben = server.connect(BEN).await;
    let sent = committed(&send(&mut ben, app, "bake", "flour", 28).await);
    results.push(("A press of Ben, a baker", [sent; 4], EVERYWHERE));

    // A session that an agent of Ben has open all the time.
    let mut bens_agent = agent(&server, BEN, true).await;
    let read = once(&mut bens_agent, app, &page, "shown").await;
    results.push(("Ben's agent", [holds(&read, FIRST); 4], EVERYWHERE));
    match change {
        Change::Handler => invoke_unit(&mut ana, app, "alone", 25).await,
        Change::Binding => {
            bind_input(&mut ana, space, app.1, bakers, 25, people(&[ANA])).await;
        }
    }
    let read = once(&mut bens_agent, app, &page, "shown").await;
    results.push((
        "Ben's agent, after Ben left",
        [holds(&read, FIRST); 4],
        NOWHERE,
    ));
    let sent = committed(&send(&mut ben, app, "bake", "sugar", 27).await);
    results.push(("A press of Ben, after leaving", [sent; 4], NOWHERE));
    // Nobody has opened a page with these people yet.
    let mut anas_agent = agent(&server, ANA, true).await;
    let read = once(&mut anas_agent, app, &page, "shown").await;
    results.push(("Ana's agent", [holds(&read, FIRST); 4], EVERYWHERE));
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "one baker"), "{change:?}");
    let lost = loses(&mut bens_page).await;
    results.push(("Ben's open page loses the notes", [lost; 4], EVERYWHERE));
    let lost = loses(&mut carls_page).await;
    results.push(("Carl's open page loses the notes", [lost; 4], EVERYWHERE));
    invoke_unit(&mut ana, app, "later", 26).await;
    let shown = holds(&received(&mut bens_page).await, LATER);
    results.push(("Ben's open page, after leaving", [shown; 4], NOWHERE));
    let shown = holds(&received(&mut carls_page).await, LATER);
    results.push(("Carl's open page, after leaving", [shown; 4], NOWHERE));
    let shown = holds(&received(&mut bens_follow).await, LATER);
    results.push(("What Ben follows, after leaving", [shown; 4], NOWHERE));
    for note in [FIRST, LATER] {
        let ben = gets(&server, BEN, app, &page, note).await;
        results.push(("Ben, after leaving", ben, NOWHERE));
        let carl = gets(&server, CARL, app, &page, note).await;
        results.push(("Carl, after leaving", carl, NOWHERE));
    }

    drop((
        ana,
        bens_page,
        bens_follow,
        carls_page,
        bens_agent,
        anas_agent,
    ));
    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    let ben = gets(&server, BEN, app, &page, FIRST).await;
    results.push(("Ben, after a restart", ben, NOWHERE));
    let ana = gets(&server, ANA, app, &page, FIRST).await;
    results.push(("Ana, after a restart", ana, EVERYWHERE));
    server.stop().await;

    let mut wrong = vec![];
    for (name, found, expected) in results {
        if found != expected {
            wrong.push(format!("{name}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{change:?}: {wrong:#?}");
}

#[tokio::test]
async fn a_role_follows_a_handler_that_changes_its_people() {
    check(Change::Handler).await;
}

#[tokio::test]
async fn a_role_follows_a_binding_that_changes_its_people() {
    check(Change::Binding).await;
}

/// A branch is private to its creator. Each owner forks the same application
/// state before anyone changes the list of bakers.
async fn personal_branches(server: &Server, space: Space) -> BTreeMap<u8, u64> {
    let mut branches = BTreeMap::new();
    for who in [ANA, BEN, CARL] {
        let mut owner = server.connect(who).await;
        let branch = instance_bindings::fork_now(&mut owner, space, 120 + who).await;
        branches.insert(who, branch);
    }
    branches
}

/// Ana gives the instance a row for Carl or any baker. Carl can always read it,
/// Ben only while he is a baker, and Ana never.
#[tokio::test]
async fn a_named_reader_and_a_role_remain_alternatives_as_the_list_changes() {
    let source = r#"
import {handler, pattern, UI, type AnyOf, type Confidential, type PatternState,
    type Principal, type UserRole} from "@commonfabric/pattern-language";
type Carl = {type: "https://commonfabric.org/cfc/atom/User"; subject: "CARL"};
type Readers = readonly [AnyOf<readonly [Carl, UserRole<"bakers">]>];
type State = {bakers: Principal[]; notes: {text: Confidential<string, Readers>}[]};
const join = handler<void, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
const leave = handler<void, State>((_, s) => { s.bakers = []; });
export const Page = pattern((s: PatternState<State>) => ({
    join: join(s), leave: leave(s), shown: s.notes.map(note => note.text).join(" "),
    [UI]: <p>{s.bakers.length}</p>
}));
"#
    .replace("CARL", &did(&id(CARL)));
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    for member in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(member), Role::Owner);
        commit(&mut ana, space, 30 + member, grant).await;
    }
    let page = pattern(&mut ana, space, &source, 40).await;
    let notes = page.relations.active["entry#Page.notes"];
    let field = page.fields[&notes].active["text"];
    let row = Value::Record([(field, text(FIRST))].into());
    let given = [
        ("bakers", people(&[])),
        ("notes", Value::Array(vec![Some(row)])),
    ];
    let app = instance(&mut ana, space, &page, 41, &given).await;
    let view = page.views.active["entry#Page.shown"];
    let branches = personal_branches(&server, space).await;
    let mut ben = server.connect(BEN).await;
    for (n, change) in (43..).zip([None, Some("join"), Some("leave")]) {
        if let Some(verb) = change {
            invoke_unit(&mut ben, app, verb, n).await;
        }
        for who in [ANA, BEN, CARL] {
            let mut reader = server.connect(who).await;
            let reply = open_view(&mut reader, subscription(app.0, app.1, view)).await;
            let read = match reply {
                ServerMessage::First(first) => holds(&first.rows, FIRST),
                ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::NotFound,
                    ..
                }) => false,
                other => panic!("{who} at {n}: {other:?}"),
            };
            let expected = who == CARL || (who == BEN && change == Some("join"));
            assert_eq!(read, expected, "{who} at {n}");
            let mut reader = server.connect(who).await;
            let base = read_bytes(&mut reader, app, view, vec![], Some(branches[&who])).await;
            assert_eq!(holds(&base, FIRST), expected, "{who} at {n} on branch");
        }
    }
    server.stop().await;
}

/// The people before an event decide what its sender may do in it. The people
/// after it decide who reads what it wrote. An event that only they may send
/// cannot change who they are, because everybody may read the list.
#[tokio::test]
async fn an_event_that_changes_a_role_has_the_people_from_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;

    let mut bens_page = stay(&server, BEN, app, &page).await;
    let mut ben = server.connect(BEN).await;
    let left = send(&mut ben, app, "goodbye", "a last note", 23).await;
    assert!(committed(&left), "{left:?}");
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "one baker"));
    let shown = once(&mut ana, app, &page, "shown").await;
    assert!(holds(&shown, "a last note"));
    assert!(!holds(&received(&mut bens_page).await, "a last note"));
    let shown = once(&mut ben, app, &page, "shown").await;
    assert!(!holds(&shown, "a last note"));
    server.stop().await;
}

/// When somebody comes onto the list, each connection hears of it at most once, and the
/// space stores the same labels for 100 open pages as for one.
#[tokio::test]
async fn a_new_person_in_a_role_costs_each_connection_one_update() {
    let mut classes = vec![];
    for (connections, pages) in [(1, 1), (20, 5)] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = setup(&server).await;
        admit(&mut ana, space).await;
        let page = pattern(&mut ana, space, BAKERY, 20).await;
        let given = [("bakers", people(&[ANA, BEN]))];
        let app = instance(&mut ana, space, &page, 21, &given).await;
        invoke_unit(&mut ana, app, "first", 22).await;
        let mut tabs = vec![];
        for _ in 0..connections {
            let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), BEN).await;
            for sub in 0..pages {
                let request = page_request(app, &page, sub);
                let reply = open_view(&mut tab, request).await;
                assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
            }
            tabs.push(tab);
        }
        let mut carl = server.connect(CARL).await;
        invoke_unit(&mut carl, app, "join", 23).await;
        invoke_unit(&mut ana, app, "second", 24).await;
        for (n, tab) in tabs.iter_mut().enumerate() {
            let updates = updates_until(tab, "the second note").await;
            assert!(updates <= 2, "connection {n}: {updates} updates");
        }
        drop((tabs, carl, ana));
        server.stop().await;
        let store = Store::open(database(dir.path(), space.0)).unwrap();
        classes.push(LabelStore::open(&store).unwrap().next_class(0).unwrap());
    }
    assert_eq!(classes[0], classes[1]);
}

/// Ben has the page open and presses while the event that removes him is on its way.
/// If his event runs first, he is a baker and adds a recipe. If it runs second, it is
/// refused. A recipe that he adds as the second one has another text.
#[tokio::test]
async fn an_event_after_the_one_that_removes_its_sender_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    let mut ben = server.connect(BEN).await;
    let mut bens_agent = agent_with(&server, BEN, Scope::ALL).await;
    for round in 0..5 {
        let nonce = 30 + 10 * round;
        if round > 0 {
            invoke_unit(&mut ben, app, "join", nonce).await;
        }
        let mut anas_page = stay(&server, ANA, app, &page).await;
        let mut bens_page = stay(&server, BEN, app, &page).await;
        let called = send(&mut bens_agent, app, "bake", "flour", nonce + 4).await;
        assert!(committed(&called), "{round}: {called:?}");
        let alone = unit_event(&mut ana, app, "alone", nonce + 1).await;
        let bake = words_event(&mut ben, app, "bake", "flour", nonce + 2).await;
        press(&mut anas_page, &alone).await;
        press(&mut bens_page, &bake).await;
        let removed = answer(&mut anas_page, &alone).await;
        assert!(committed(&removed), "{round}: {removed:?}");
        answer(&mut bens_page, &bake).await;
        let size = once(&mut ana, app, &page, "size").await;
        assert!(holds(&size, "one baker"), "{round}");

        // The same page sends again after the removal, and so does Ben's agent.
        let again = words_event(&mut ben, app, "bake", "flour", nonce + 3).await;
        press(&mut bens_page, &again).await;
        let refused = answer(&mut bens_page, &again).await;
        assert!(!committed(&refused), "{round}: {refused:?}");
        let called = send(&mut bens_agent, app, "bake", "flour", nonce + 5).await;
        assert!(!committed(&called), "{round}: {called:?}");
        let baked = once(&mut ana, app, &page, "baked").await;
        assert!(holds(&baked, "flour"), "{round}");
        assert!(!holds(&baked, "too late"), "{round}");
    }
    server.stop().await;
}

/// A handler can empty the list. Only the notes go away with it, and whoever
/// comes into the list later reads them.
#[tokio::test]
async fn a_handler_that_empties_a_role_hides_only_what_the_role_protects() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    invoke_unit(&mut ana, app, "nobody", 23).await;
    for restarted in [false, true] {
        for who in [ANA, BEN, CARL] {
            let mut reader = server.connect(who).await;
            let size = once(&mut reader, app, &page, "size").await;
            assert!(holds(&size, "no baker"), "{who} {restarted}");
            let found = gets(&server, who, app, &page, FIRST).await;
            assert_eq!(found, NOWHERE, "{who} {restarted}");
        }
        if !restarted {
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
        }
    }
    let mut ben = server.connect(BEN).await;
    invoke_unit(&mut ben, app, "join", 24).await;
    for (who, expected) in [(ANA, NOWHERE), (BEN, EVERYWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    server.stop().await;
}

/// A list that not everybody may read names nobody, until the instance gets one
/// that everybody may read.
#[tokio::test]
async fn a_private_list_names_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut ana, space, class) = private_space(dir.path()).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    let private = [(1, people(&[ANA, BEN])), (2, Value::Int(class.into()))];
    let private = Value::Record(private.into());
    let bakers = page.exports.active["input:entry#Page.bakers"];
    bind_input(&mut ana, space, app.1, bakers, 23, private).await;
    // Ben may not read an input of the instance, and gets nothing of it.
    let open = once(&mut ana, app, &page, "open").await;
    assert!(holds(&open, "open text"));
    for who in [ANA, BEN] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, NOWHERE, "{who}");
    }
    bind_input(&mut ana, space, app.1, bakers, 24, people(&[ANA])).await;
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    server.stop().await;
}

/// The supplied value has a public label. The pattern itself protects the list.
#[tokio::test]
async fn the_declared_label_of_a_list_also_protects_its_members() {
    let source = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState,
    type Principal, type UserRole} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {
    bakers: Confidential<Principal[], Owner>;
    notes: Default<{text: Confidential<string, readonly [UserRole<"bakers">]>}[], []>;
};
const first = handler<void, State>((_, s) => { s.notes.push({text: "the first note"}); });
export const Page = pattern((s: PatternState<State>) => ({
    first: first(s), open: "open text", shown: s.notes.map(note => note.text).join(" "),
    [UI]: <div>{s.notes.map(note => <p>{note.text}</p>)}</div>
}));
"#
    .replace("OWNER", &did(&id(ANA)));
    let public = source.replace("Confidential<Principal[], Owner>", "Principal[]");
    for (source, visible) in [(&public, true), (&source, false)] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = setup(&server).await;
        admit(&mut ana, space).await;
        let page = pattern(&mut ana, space, source, 20).await;
        let given = [("bakers", people(&[ANA, BEN]))];
        let app = instance(&mut ana, space, &page, 21, &given).await;
        invoke_unit(&mut ana, app, "first", 22).await;
        for who in [ANA, BEN] {
            let mut reader = server.connect(who).await;
            let open = once(&mut reader, app, &page, "open").await;
            assert!(holds(&open, "open text"), "{who}");
            let shown = page.views.active["entry#Page.shown"];
            let reply = open_view(&mut reader, subscription(app.0, app.1, shown)).await;
            assert!(
                matches!(
                    reply,
                    ServerMessage::First(_)
                        | ServerMessage::Refusal(RefusalMessage {
                            reason: Refusal::NotFound,
                            ..
                        })
                ),
                "{who} {reply:?}"
            );
            assert_eq!(holds(&reply.encode().unwrap(), FIRST), visible, "{who}");
        }
        server.stop().await;
    }
}

/// A page of another instance shows the notes to who has the role, also if it
/// belongs to another space.
#[tokio::test]
async fn a_page_of_another_instance_follows_a_handler_that_changes_a_role() {
    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({"creators": {(did(&id(ANA))): 2}});
    fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, near) = setup(&server).await;
    let far = (id(11), create(&mut ana, &genesis(11, ANA, 8)).await);
    for space in [near, far] {
        admit(&mut ana, space).await;
    }
    let bakery = pattern(&mut ana, near, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, near, &bakery, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;

    let content = r#"<p>{isUnavailable(s.card.shown) ? "a secret" : s.card.shown}</p>"#;
    let source = owned_page("card: InstanceRef<{shown: string}>", content, false);
    let mut readers = vec![];
    let cards = [
        (30, near, Value::Ref(app.1)),
        (32, far, address(&server, app)),
    ];
    for (n, space, card) in cards {
        let page = pattern(&mut ana, space, &source, n).await;
        let reader = instance(&mut ana, space, &page, n + 1, &[("card", card)]).await;
        let first = open(&server, BEN, reader, &page).await.encode().unwrap();
        assert!(holds(&first, FIRST), "in the same space: {}", space == near);
        let tab = stay(&server, BEN, reader, &page).await;
        readers.push((space == near, reader, page, tab));
    }
    let mut wrong = vec![];
    invoke_unit(&mut ana, app, "alone", 23).await;
    for (same, reader, page, tab) in &mut readers {
        let hidden = gets_words(tab, HIDDEN).await;
        let first = open(&server, BEN, *reader, page).await.encode().unwrap();
        if !hidden || !holds(&first, HIDDEN) || holds(&first, FIRST) {
            wrong.push(("after leaving", *same, hidden));
        }
    }
    invoke_unit(&mut ana, app, "later", 24).await;
    for (same, _, _, tab) in &mut readers {
        if holds(&received(tab).await, LATER) {
            wrong.push(("a later note", *same, false));
        }
    }
    let mut ben = server.connect(BEN).await;
    invoke_unit(&mut ben, app, "join", 25).await;
    for (same, reader, page, tab) in &mut readers {
        let shown = gets_words(tab, LATER).await;
        let first = open(&server, BEN, *reader, page).await.encode().unwrap();
        if !shown || !holds(&first, LATER) {
            wrong.push(("after joining again", *same, shown));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// The root of a space and a page with a text editor show the notes to who has the
/// role in the instance that they are from.
#[tokio::test]
async fn a_root_and_a_page_with_an_editor_follow_the_role_of_the_card_they_show() {
    use super::instance_bindings::{designate, save_as, space_for_root};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut ana = server.connect(ANA).await;
    let space = space_for_root(&mut ana).await;
    admit(&mut ana, space).await;
    let bakery = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &bakery, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;

    let content = r#"<p>{isUnavailable(s.card.shown) ? "a secret" : s.card.shown}</p>"#;
    let mut pages = vec![];
    for (n, root) in [(30, true), (32, false)] {
        let source = owned_page("card: InstanceRef<{shown: string}>", content, !root);
        let page = save_as(&mut ana, space, &source, n, root).await;
        let card = [("card", Value::Ref(app.1))];
        let reader = instance(&mut ana, space, &page, n + 1, &card).await;
        if root {
            designate(&mut ana, reader).await;
        }
        pages.push((root, reader, page));
    }
    // A new instance ends the open pages of a root, so they open after the last one.
    let mut readers = vec![];
    for (root, reader, page) in pages {
        let first = open(&server, BEN, reader, &page).await.encode().unwrap();
        assert!(holds(&first, FIRST), "root: {root}");
        let tab = stay(&server, BEN, reader, &page).await;
        readers.push((root, reader, page, tab));
    }
    // The step, whether it is the root, and whether the open page and a new one are
    // right.
    let mut wrong = vec![];
    invoke_unit(&mut ana, app, "alone", 23).await;
    for (root, reader, page, tab) in &mut readers {
        let hidden = gets_words(tab, HIDDEN).await;
        let first = open(&server, BEN, *reader, page).await.encode().unwrap();
        let opened = holds(&first, HIDDEN) && !holds(&first, FIRST);
        if !hidden || !opened {
            wrong.push(("after leaving", *root, hidden, opened));
        }
    }
    invoke_unit(&mut ana, app, "later", 24).await;
    for (root, _, _, tab) in &mut readers {
        if holds(&received(tab).await, LATER) {
            wrong.push(("a later note", *root, false, true));
        }
    }
    let mut ben = server.connect(BEN).await;
    invoke_unit(&mut ben, app, "join", 25).await;
    for (root, reader, page, tab) in &mut readers {
        let shown = gets_words(tab, LATER).await;
        let first = open(&server, BEN, *reader, page).await.encode().unwrap();
        let opened = holds(&first, LATER);
        if !shown || !opened {
            wrong.push(("after joining again", *root, shown, opened));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// An instance can lend its notes to another one of the same pattern.
const CARDS: &str = r#"
import {handler, pattern, UI, type Confidential, type PatternState, type Principal, type UserRole}
    from "@commonfabric/pattern-language";
type State = {
    bakers: Principal[];
    notes: Confidential<{text: string}[], readonly [UserRole<"bakers">]>;
};
const join = handler<void, State>((_, s, {issuer}) => { s.bakers = [...s.bakers, issuer]; });
const alone = handler<void, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
export const Page = pattern((s: PatternState<State>) => ({
    join: join(s), alone: alone(s), many: s.bakers.length === 1 ? "one baker" : "more bakers",
    [UI]: <div>{s.notes.map(note => <p>{note.text}</p>)}</div>
}));
"#;

/// A note is for the people who have the role in the instance that it belongs to and
/// in the one that shows it.
#[tokio::test]
async fn a_borrowed_list_is_for_the_people_of_both_instances() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, CARDS, 20).await;
    let relation = page.relations.active["entry#Page.notes"];
    let field = page.fields[&relation].active["text"];
    let notes = Value::Record([(field, text(FIRST))].into());
    let given = [
        ("bakers", people(&[ANA, BEN])),
        ("notes", Value::Array(vec![Some(notes)])),
    ];
    let lender = instance(&mut ana, space, &page, 21, &given).await;
    // Only the borrower has Carl.
    let all = people(&[CARL, BEN, ANA]);
    let given = [("bakers", all), ("notes", Value::Ref(lender.1))];
    let borrower = instance(&mut ana, space, &page, 22, &given).await;

    let shows = async |server: &Server, app: Space| {
        let mut shown = vec![];
        for who in [ANA, BEN, CARL] {
            let first = open(server, who, app, &page).await.encode().unwrap();
            shown.push(holds(&first, FIRST));
        }
        shown
    };
    for app in [lender, borrower] {
        assert_eq!(shows(&server, app).await, [true, true, false]);
    }
    let mut bens_page = stay(&server, BEN, borrower, &page).await;

    invoke_unit(&mut ana, lender, "alone", 24).await;
    assert!(loses(&mut bens_page).await);
    for restarted in [false, true] {
        for app in [lender, borrower] {
            let shown = shows(&server, app).await;
            assert_eq!(shown, [true, false, false], "restarted: {restarted}");
        }
        if !restarted {
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
        }
    }
    let mut carl = server.connect(CARL).await;
    invoke_unit(&mut carl, lender, "join", 25).await;
    for app in [lender, borrower] {
        assert_eq!(shows(&server, app).await, [true, false, true]);
    }
    // The lender keeps its notes for its own people.
    invoke_unit(&mut carl, borrower, "alone", 26).await;
    assert_eq!(shows(&server, lender).await, [true, false, true]);
    assert_eq!(shows(&server, borrower).await, [false, false, true]);
    server.stop().await;
}

/// Whether a person who has the address of each row gets a note from one of them.
async fn by_address(server: &Server, who: u8, app: Space, space: Space, rows: &[[u8; 32]]) -> bool {
    note_by_address(server, who, app, space, rows)
        .await
        .is_some()
}

/// The last answer with a note that a person gets for these addresses.
async fn note_by_address(
    server: &Server,
    who: u8,
    app: Space,
    space: Space,
    rows: &[[u8; 32]],
) -> Option<Vec<u8>> {
    let mut reader = server.connect(who).await;
    // A session can read only a row whose identifier it got.
    let found = lookup_address(&mut reader, written(server, space)).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
    let mut note = None;
    for &row in rows {
        let found = lookup_address(&mut reader, written(server, (app.0, row))).await;
        let mut parameters = 1u32.to_le_bytes().to_vec();
        parameters.push(5);
        parameters.extend(32u32.to_le_bytes());
        parameters.extend(row);
        let view = commonfabric_core_server::describe::ROW;
        let reply = read_bytes(&mut reader, space, view, parameters, None).await;
        let held = holds(&reply, FIRST);
        assert!(!held || matches!(found, Resolved::Found { .. }));
        if held {
            note = Some(reply);
        }
    }
    note
}

/// Whether the labels of an answer limit the time for which its reader has the row.
fn ends(reply: &[u8]) -> bool {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_protocol::payload::{Edit, decode_projection};

    let ServerMessage::First(first) = ServerMessage::decode(reply).unwrap() else {
        panic!("No row")
    };
    let limited = |label: &Label| {
        let mut atoms = label.confidentiality.iter().flatten();
        atoms.any(|atom| matches!(atom, Atom::Expires(_)))
    };
    let changes = decode_projection(&first.rows, false).unwrap();
    changes.into_values().flatten().any(|edit| match edit {
        Edit::Existence(label) => limited(&label),
        Edit::Update { label, fields, .. } => {
            let fields = fields.values().flatten();
            label.iter().any(limited) || fields.flat_map(|field| &field.labels).any(limited)
        }
        _ => false,
    })
}

fn written(server: &Server, of: Space) -> String {
    let Value::Text(address) = address(server, of) else {
        unreachable!()
    };
    String::from_utf8(address.to_vec()).unwrap()
}

/// LABEL-80. Somebody can send the address of a row to a person who does not see the
/// row on the page. The address gives that person nothing. Everybody else reads the
/// row with its address too.
#[tokio::test]
async fn the_address_of_a_row_is_for_the_readers_of_the_row() {
    let team = r#"readonly [UserRole<"bakers">]"#;
    let person = format!(
        "readonly [{{ type: \"https://commonfabric.org/cfc/atom/User\"; subject: \"{}\" }}]",
        did(&id(ANA))
    );
    for (readers, before, after) in [
        (team, [true, true, false], [true, false, false]),
        (&person, [true, false, false], [true, false, false]),
    ] {
        for notes in [
            format!("Confidential<{{text: string}}[], {readers}>"),
            format!("MaxConfidentiality<{{text: string}}[], {readers}>"),
            format!("{{text: Confidential<string, {readers}>}}[]"),
        ] {
            let list = r#"Confidential<{text: string}[], readonly [UserRole<"bakers">]>"#;
            let source = CARDS.replace(list, &notes).replace(
                "type Confidential",
                "type Confidential, type MaxConfidentiality",
            );
            assert!(source.contains(&notes));
            let dir = tempfile::tempdir().unwrap();
            let server = Server::start(dir.path(), 99).await;
            let (mut ana, space) = setup(&server).await;
            admit(&mut ana, space).await;
            let page = pattern(&mut ana, space, &source, 20).await;
            let relation = page.relations.active["entry#Page.notes"];
            let field = page.fields[&relation].active["text"];
            let note = Value::Record([(field, text(FIRST))].into());
            let given = [
                ("bakers", people(&[ANA, BEN])),
                ("notes", Value::Array(vec![Some(note)])),
            ];
            let app = instance(&mut ana, space, &page, 21, &given).await;
            let rows = rows_of(dir.path(), app.0);
            for (expected, left) in [(before, false), (after, true)] {
                if left {
                    invoke_unit(&mut ana, app, "alone", 22).await;
                }
                for (who, reads) in [ANA, BEN, CARL].into_iter().zip(expected) {
                    let first = open(&server, who, app, &page).await.encode().unwrap();
                    assert_eq!(holds(&first, FIRST), reads, "{notes}: the page for {who}");
                    let found = by_address(&server, who, app, space, &rows).await;
                    assert_eq!(found, reads, "{notes}: the address for {who}");
                }
            }
            server.stop().await;
        }
    }
}

/// A note in a list that each person has for themselves. Only the bakers may read one.
#[tokio::test]
async fn the_address_of_a_personal_row_is_for_its_person_while_the_page_shows_it() {
    for limit in ["Confidential", "MaxConfidentiality"] {
        let notes = r#"notes: Confidential<{text: string}[], readonly [UserRole<"bakers">]>;"#;
        let own = format!(
            r#"notes: PerUser<{limit}<Default<{{text: string}}[], []>, readonly [UserRole<"bakers">]>>;"#
        );
        let source = CARDS
            .replace(notes, &own)
            .replace("type Confidential", "type Confidential, type Default, type MaxConfidentiality, type PerUser")
            .replace("const join =", r#"const note = handler<void, State>((_, s) => { s.notes.push({text: "the first note"}); });
const join ="#)
            .replace("join: join(s),", "note: note(s), join: join(s),");
        assert!(source.contains(&own) && source.contains("note: note(s)"));
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = setup(&server).await;
        admit(&mut ana, space).await;
        let page = pattern(&mut ana, space, &source, 20).await;
        let given = [("bakers", people(&[ANA, BEN]))];
        let app = instance(&mut ana, space, &page, 21, &given).await;
        let mut ben = server.connect(BEN).await;
        invoke_unit(&mut ben, app, "note", 22).await;
        let bens = rows_of(dir.path(), app.0);
        for (left, expected) in [(false, true), (true, false)] {
            if left {
                invoke_unit(&mut ana, app, "alone", 23).await;
            }
            for who in [ANA, BEN] {
                let reads = expected && who == BEN;
                let first = open(&server, who, app, &page).await.encode().unwrap();
                assert_eq!(holds(&first, FIRST), reads, "{limit}: the page for {who}");
                let found = by_address(&server, who, app, space, &bens).await;
                assert_eq!(found, reads, "{limit}: the address for {who}");
            }
        }
        server.stop().await;
    }
}

/// An instance can take the people of a role from a field of another instance. They
/// have the role until the row with that field expires, or that instance is removed.
/// Somebody whom the rule names for themselves reads the row in any case.
#[tokio::test]
async fn the_address_of_a_row_ends_with_the_role_that_reads_it() {
    use commonfabric_core_ir::{identity::Id, plan::InputId};
    use commonfabric_core_store::instances::{Binding, Link, Source};

    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let grant = SpaceVerb::Grant(person(DAN), Role::Writer);
    commit(&mut ana, space, 110, grant).await;
    let dan = did(&id(DAN));
    let readers = format!(
        r#"readonly [AnyOf<readonly [UserRole<"bakers">, {{ type: "https://commonfabric.org/cfc/atom/User"; subject: "{dan}" }}]>]"#
    );
    let source = CARDS
        .replace(r#"readonly [UserRole<"bakers">]"#, &readers)
        .replace("type Confidential", "type AnyOf, type Confidential");
    assert!(source.contains(&*dan));
    let page = pattern(&mut ana, space, &source, 20).await;
    let given = |bakers, notes| [("bakers", people(bakers)), ("notes", Value::Array(notes))];
    let lender = instance(&mut ana, space, &page, 21, &given(&[BEN], vec![])).await;
    // A field has a row once a handler assigns it.
    invoke_unit(&mut ana, lender, "join", 22).await;
    let relation = page.relations.active["entry#Page.notes"];
    let note = Value::Record([(page.fields[&relation].active["text"], text(FIRST))].into());
    let given = given(&[CARL], vec![Some(note)]);
    let app = instance(&mut ana, space, &page, 23, &given).await;
    let rows = rows_of(dir.path(), app.0);
    server.stop().await;

    let (relation, field) = (page.fields.iter())
        .find_map(|(&relation, fields)| Some((relation, *fields.active.get("bakers")?)))
        .unwrap();
    let expires = |at: Option<i64>| {
        let db = rusqlite::Connection::open(database(dir.path(), space.0)).unwrap();
        let mut rows = vec![];
        for table in tables_in(&db) {
            let select = format!("SELECT id FROM {table} WHERE owner = ?");
            let row = db.query_row(&select, [lender.1], |row| row.get::<_, [u8; 32]>(0));
            rows.extend(row);
            let update = format!("UPDATE {table} SET expiry = ? WHERE owner = ?");
            db.execute(&update, rusqlite::params![at, lender.1])
                .unwrap();
        }
        let [row] = rows[..] else {
            panic!("The lender has one row, not {}", rows.len())
        };
        row
    };
    let bakers = Binding {
        source: Source::Reference(Link {
            instance: lender.1,
            relation,
            row: expires(None),
            field,
            label: 0,
            supplier: 0,
            writable: false,
        }),
        fields: Default::default(),
        allow_skip: false,
    };
    let input = InputId(page.exports.active["input:entry#Page.bakers"]);
    let mut store = Store::open(database(dir.path(), space.0)).unwrap();
    store
        .write(|w| w.rebind(Id::from_bytes(app.1), input, &bakers))
        .unwrap();
    drop(store);

    for (end, lasts) in [(None, true), (Some(1_000), true), (Some(-1_000), false)] {
        expires(end.map(|seconds| now() as i64 / 1_000 + seconds));
        server = Server::start(dir.path(), 99).await;
        for who in [ANA, BEN, CARL] {
            let reads = lasts && who != CARL;
            let first = open(&server, who, app, &page).await.encode().unwrap();
            assert_eq!(holds(&first, FIRST), reads, "{end:?}: the page for {who}");
            let found = note_by_address(&server, who, app, space, &rows).await;
            assert_eq!(found.is_some(), reads, "{end:?}: the address for {who}");
            let ends = found.is_some_and(|reply| ends(&reply));
            assert_eq!(ends, reads && end.is_some(), "{end:?}: the end for {who}");
        }
        let found = note_by_address(&server, DAN, app, space, &rows).await;
        assert!(!ends(&found.unwrap()), "{end:?}: the end for {DAN}");
        server.stop().await;
    }

    expires(None);
    server = Server::start(dir.path(), 99).await;
    ana = server.connect(ANA).await;
    for removed in [false, true] {
        if removed {
            let remove = event(space, 30, SpaceVerbId::Remove, one(lender.1), None);
            assert_eq!(result(&invoke(&mut ana, remove).await), &Value::Unit);
        }
        for who in [ANA, BEN, CARL] {
            let reads = !removed && who != CARL;
            let first = open(&server, who, app, &page).await.encode().unwrap();
            assert_eq!(holds(&first, FIRST), reads, "{removed}: the page for {who}");
            let found = by_address(&server, who, app, space, &rows).await;
            assert_eq!(found, reads, "{removed}: the address for {who}");
        }
        assert!(by_address(&server, DAN, app, space, &rows).await);
    }
    server.stop().await;
}

/// The tables that hold rows of patterns.
fn tables_in(db: &rusqlite::Connection) -> Vec<String> {
    let tables = "SELECT m.name FROM sqlite_schema m WHERE m.type='table'
        AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='owner')
        AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='expiry')";
    let mut tables = db.prepare(tables).unwrap();
    let tables = tables.query_map([], |row| row.get(0)).unwrap();
    tables.map(Result::unwrap).collect()
}

/// The identifiers of all rows in the lists of a space.
fn rows_of(dir: &std::path::Path, space: [u8; 32]) -> Vec<[u8; 32]> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(database(dir, space), flags).unwrap();
    let mut rows = vec![];
    for table in tables_in(&db) {
        let mut select = db.prepare(&format!("SELECT id FROM {table}")).unwrap();
        let ids = select
            .query_map([], |row| row.get::<_, [u8; 32]>(0))
            .unwrap();
        rows.extend(ids.map(Result::unwrap));
    }
    rows
}

/// Another pattern has a list and a handler with the same names, and knows the
/// bakery.
const OTHER: &str = r#"
import {handler, pattern, UI, type InstanceRef, type PatternState, type Principal}
    from "@commonfabric/pattern-language";
type State = {bakers: Principal[]; card: InstanceRef<{size: string}>};
const alone = handler<void, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
export const Page = pattern((s: PatternState<State>) => ({
    alone: alone(s), many: s.bakers.length === 1 ? "one of its own" : "nobody",
    [UI]: <p>{s.card.size}</p>
}));
"#;

/// A member of the space cannot change the people of a role with a handler of
/// another pattern, nor with a new binding.
#[tokio::test]
async fn another_pattern_does_not_change_the_people_of_a_role() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    let other = pattern(&mut ana, space, OTHER, 23).await;
    let given = [("bakers", people(&[])), ("card", Value::Ref(app.1))];
    let own = instance(&mut ana, space, &other, 24, &given).await;

    // The handler changes the list of its own instance.
    let mut carl = server.connect(CARL).await;
    invoke_unit(&mut carl, own, "alone", 25).await;
    let many = once(&mut carl, own, &other, "many").await;
    assert!(holds(&many, "one of its own"));

    // The same handler does not run on the bakery.
    let mut taken = unit_event(&mut carl, own, "alone", 26).await;
    taken.instance = app.1.to_vec();
    let reply = invoke(&mut carl, taken).await;
    let kind = &reply.outcomes[0].kind;
    assert!(!committed(kind), "{kind:?}");

    let bakers = page.exports.active["input:entry#Page.bakers"];
    let binding = [
        (1, Value::Bytes(app.1.to_vec())),
        (2, Value::Int(bakers.into())),
        (3, people(&[CARL])),
    ];
    let binding = arguments(&binding.into()).unwrap();
    let binding = event(app, 27, SpaceVerbId::Bind, binding, None);
    let reply = invoke(&mut carl, binding).await;
    let kind = &reply.outcomes[0].kind;
    assert!(!committed(kind), "{kind:?}");

    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "two bakers"));
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, EVERYWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    server.stop().await;
}

/// The branch has the first note but uses the people who may read it now.
#[tokio::test]
async fn a_branch_follows_the_live_members_of_a_role_that_protects_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    // Opening a branch requires a space owner, independently of the role.
    for member in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(member), Role::Owner);
        commit(&mut ana, space, 100 + member, grant).await;
    }
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    let branches = personal_branches(&server, space).await;
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), BEN).await;
    let view = page.views.active["entry#Page.[UI]"];
    let request = ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap();
    let request = request.encode_scoped(Some(branches[&BEN])).unwrap();
    let first = open_view(&mut tab, request).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
    assert!(holds(&first.encode().unwrap(), FIRST));
    let mut carl = server.connect(CARL).await;
    for (step, expected) in [
        [true, true, false],
        [true, false, false],
        [true, false, true],
    ]
    .into_iter()
    .enumerate()
    {
        match step {
            1 => {
                invoke_unit(&mut ana, app, "alone", 24).await;
                assert!(loses(&mut tab).await);
                let size = page.views.active["entry#Page.size"];
                let base = read_bytes(&mut ana, app, size, vec![], Some(branches[&ANA])).await;
                let live = once(&mut ana, app, &page, "size").await;
                assert!(holds(&base, "two bakers"));
                assert!(holds(&live, "one baker"));
            }
            2 => invoke_unit(&mut carl, app, "join", 25).await,
            _ => {}
        }
        for (who, may_read) in [ANA, BEN, CARL].into_iter().zip(expected) {
            let mut reader = server.connect(who).await;
            for name in ["open", "shown", "baked"] {
                let view = page.views.active[&format!("entry#Page.{name}")];
                let reply = read_bytes(&mut reader, app, view, vec![], Some(branches[&who])).await;
                if name == "open" {
                    assert!(holds(&reply, "open text"), "{who} at {step}");
                } else {
                    assert_eq!(holds(&reply, FIRST), may_read, "{who} at {step} in {name}");
                }
            }
        }
    }
    server.stop().await;
}

/// A root publishes a wish even for people with no page open at the edit.
/// The second policy gives each such reader a different label. Ben stays
/// connected to a wish whose value and role are in different relations.
#[tokio::test]
async fn a_wish_follows_the_role_of_its_root_while_readers_are_away() {
    use super::instance_bindings::{designate, save_as, space_for_root};

    let source = r#"
import {handler, pattern, UI, type AnyOf, type Confidential, type CurrentPrincipal,
    type Default, type JSX, type PatternState, type Principal, type UserRole,
    type Verb} from "@commonfabric/pattern-language";
type Me = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
type Bakers = readonly [UserRole<"bakers">];
type State = {
    bakers: Principal[];
    titles: Default<{text: Confidential<string, Bakers>}[], []>;
    notes: Default<{text: Confidential<string, readonly [AnyOf<readonly [Me, UserRole<"bakers">]>]>}[], []>;
};
const write = handler<{}, State>((_, s) => { s.titles.push({text: "written"}); });
const alone = handler<{}, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
export const Page = pattern((s: PatternState<State>): {
    title: Confidential<string, Bakers>; write: Verb<{}>; alone: Verb<{}>; [UI]: JSX.Element
} => ({
    title: s.titles.map(item => item.text).join(" "), write: write(s), alone: alone(s), [UI]: <p>{s.notes.length}</p>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut ana = server.connect(ANA).await;
    let space = space_for_root(&mut ana).await;
    for who in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(who), Role::Reader);
        commit(&mut ana, space, 30 + who, grant).await;
    }
    let card = save_as(&mut ana, space, source, 1, true).await;
    let given = [("bakers", people(&[ANA, BEN, CARL]))];
    let root = instance(&mut ana, space, &card, 2, &given).await;
    designate(&mut ana, root).await;
    invoke_unit(&mut ana, root, "write", 3).await;
    let consumer = r#"
import {isUnavailable, pattern, type PatternState, type Wish, UI} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{name?: Wish<string, "space", "title">}>) => ({
    [UI]: <p>{isUnavailable(s.name) ? "withheld" : s.name ?? "missing"}</p>
}));
"#;
    let page = pattern(&mut ana, space, consumer, 4).await;
    let app = instance(&mut ana, space, &page, 5, &[]).await;
    let view = page.views.active["entry#Page.[UI]"];
    let mut ben = socket::authenticate_url(format!("ws://{}/ws", server.addr), BEN).await;
    let before = open_view(&mut ben, subscription(app.0, app.1, view)).await;
    assert!(
        matches!(&before, ServerMessage::First(first) if holds(&first.rows, "written")),
        "{before:?}"
    );
    invoke_unit(&mut ana, root, "alone", 6).await;
    assert!(gets_words(&mut ben, "withheld").await);
    for who in [ANA, BEN, CARL] {
        let answer = open(&server, who, app, &page).await;
        let ServerMessage::First(first) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(holds(&first.rows, "written"), who == ANA, "person {who}");
        assert_eq!(holds(&first.rows, "withheld"), who != ANA, "person {who}");
    }
    server.stop().await;
}
