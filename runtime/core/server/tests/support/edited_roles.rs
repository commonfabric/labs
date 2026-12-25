//! Who reads the values for a role after somebody changes its people.

use std::time::Duration;

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::describe::Type;

use super::{
    cross_space_verbs::{described, holds, plan_changed},
    instance_bindings::{
        address, bind_input, fork_now, instance, open, open_view, owned_page, pattern,
        private_space, text,
    },
    roles::agent,
    *,
};

/// The bakers can change in a handler, and whoever may administer the instance
/// can give it other ones.
const BAKERY: &str = r#"
import {handler, isUnavailable, pattern, searchText, UI, type Confidential, type Default, type PatternState,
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
const enter = handler<{code: Confidential<string, Bakers>}, State>((_, s, {issuer}) => {
    s.bakers = [...s.bakers, issuer];
});
const goodbye = handler<{text: string}, State>(({text}, s, {issuer}) => {
    s.bakers = s.bakers.filter(baker => baker !== issuer);
    s.notes.push({text});
});
export const Page = pattern((s: PatternState<State>) => ({
    first: first(s), second: second(s), later: later(s), join: join(s), alone: alone(s),
    nobody: nobody(s), enter: enter(s), goodbye: goodbye(s),
    size: s.bakers.length === 0 ? "no baker" : s.bakers.length === 1 ? "one baker"
        : s.bakers.length === 2 ? "two bakers" : "three bakers",
    shown: s.notes.map(note => note.text).join(" "),
    open: "open text",
    found: searchText(s.recipes, "note", {fields: recipe => [recipe.text]})
        .map(hit => hit.row.text),
    [UI]: <div>{s.notes.map(note => <p>{isUnavailable(note.text) ? "a secret" : note.text}</p>)}</div>
}));
"#;

const ANA: u8 = 1;
const BEN: u8 = 2;
const CARL: u8 = 3;

const FIRST: &str = "the first note";
const LATER: &str = "the later note";
/// What a page shows in place of a note that its viewer may not read.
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
    let export = exchange(&mut reader, subscription(app.0, app.1, shown)).await;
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
    let shape = described(socket, app).await;
    let verb = shape.exports.iter().find(|e| e.name == name).unwrap();
    let Some(Type::Record(fields)) = &verb.event else {
        panic!("{verb:?}")
    };
    let words = arguments(&[(fields[0].id, text(words))].into()).unwrap();
    let mut message = event(app, nonce, SpaceVerbId::Leave, words, None);
    message.handler = verb.id;
    message.plan = Some(shape.plan_hash.0);
    let mut reply = invoke(socket, message).await;
    reply.outcomes.remove(0).kind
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
    let mut carls_page = stay(&server, CARL, app, &page).await;
    // A subscription to one export, as `cf follow` has it.
    let mut bens_follow = server.connect(BEN).await;
    let shown = page.views.active["entry#Page.shown"];
    exchange(&mut bens_follow, subscription(app.0, app.1, shown)).await;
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
    let shown = holds(&received(&mut carls_page).await, FIRST);
    results.push(("Carl's open page, after joining", [shown; 4], EVERYWHERE));
    let carl = gets(&server, CARL, app, &page, FIRST).await;
    results.push(("Carl, after joining", carl, EVERYWHERE));

    // The page of a baker goes on when another one joins.
    invoke_unit(&mut ana, app, "second", 24).await;
    let shown = holds(&received(&mut bens_page).await, "the second note");
    results.push(("Ben's open page, a baker", [shown; 4], EVERYWHERE));
    let shown = holds(&received(&mut bens_follow).await, "the second note");
    results.push(("What Ben follows, a baker", [shown; 4], EVERYWHERE));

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
    // Nobody has opened a page with these people yet.
    let mut anas_agent = agent(&server, ANA, true).await;
    let read = once(&mut anas_agent, app, &page, "shown").await;
    results.push(("Ana's agent", [holds(&read, FIRST); 4], EVERYWHERE));
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "one baker"), "{change:?}");
    let hidden = holds(&received(&mut bens_page).await, HIDDEN);
    results.push(("Ben's open page loses the notes", [hidden; 4], EVERYWHERE));
    invoke_unit(&mut ana, app, "later", 26).await;
    let shown = holds(&received(&mut bens_page).await, LATER);
    results.push(("Ben's open page, after leaving", [shown; 4], NOWHERE));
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

/// The people before an event decide what its sender may do in it. The people
/// after it decide who reads what it wrote.
#[tokio::test]
async fn an_event_that_changes_a_role_has_the_people_from_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;

    // Only a baker may send the code, also if the event makes its sender one.
    let mut carl = server.connect(CARL).await;
    let refused = send(&mut carl, app, "enter", "flour", 22).await;
    assert!(matches!(refused, Outcome::Refused { .. }), "{refused:?}");
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "two bakers"));

    let mut bens_page = stay(&server, BEN, app, &page).await;
    let mut ben = server.connect(BEN).await;
    let left = send(&mut ben, app, "goodbye", "a last note", 23).await;
    assert!(!matches!(left, Outcome::Refused { .. }), "{left:?}");
    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "one baker"));
    let shown = once(&mut ana, app, &page, "shown").await;
    assert!(holds(&shown, "a last note"));
    assert!(!holds(&received(&mut bens_page).await, "a last note"));
    let shown = once(&mut ben, app, &page, "shown").await;
    assert!(!holds(&shown, "a last note"));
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

/// A list that not everybody may read names nobody, until a handler stores one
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
    for who in [ANA, BEN] {
        let mut reader = server.connect(who).await;
        let open = once(&mut reader, app, &page, "open").await;
        assert!(holds(&open, "open text"), "{who}");
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, NOWHERE, "{who}");
    }
    invoke_unit(&mut ana, app, "alone", 24).await;
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    server.stop().await;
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
        let hidden = holds(&received(tab).await, HIDDEN);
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
        let shown = holds(&received(tab).await, LATER);
        let first = open(&server, BEN, *reader, page).await.encode().unwrap();
        if !shown || !holds(&first, LATER) {
            wrong.push(("after joining again", *same, shown));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// A branch has its own list, and so has the space that it started from.
#[tokio::test]
async fn a_branch_has_the_people_that_its_own_list_has() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    admit(&mut ana, space).await;
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;
    let shown = page.views.active["entry#Page.shown"];
    let branch = fork_now(&mut ana, space, 23).await;
    for (n, verb, expected) in [(24, "nobody", false), (25, "alone", true)] {
        let event = unit_event(&mut ana, app, verb, n).await;
        let event = ClientMessage::Event(event);
        let reply = exchange(&mut ana, event.encode_scoped(Some(branch)).unwrap()).await;
        let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(result(&frame), &Value::Unit, "{verb}");
        let read = read_bytes(&mut ana, app, shown, vec![], Some(branch)).await;
        assert_eq!(holds(&read, FIRST), expected, "{verb}");
        for who in [ANA, BEN] {
            let found = gets(&server, who, app, &page, FIRST).await;
            assert_eq!(found, EVERYWHERE, "{who} after {verb}");
        }
    }
    server.stop().await;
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
    let refused = matches!(kind, Outcome::Refused { .. }) || plan_changed(kind);
    assert!(refused, "{kind:?}");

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
    assert!(matches!(kind, Outcome::Refused { .. }), "{kind:?}");

    let size = once(&mut ana, app, &page, "size").await;
    assert!(holds(&size, "two bakers"));
    for (who, expected) in [(ANA, EVERYWHERE), (BEN, EVERYWHERE), (CARL, NOWHERE)] {
        let found = gets(&server, who, app, &page, FIRST).await;
        assert_eq!(found, expected, "{who}");
    }
    server.stop().await;
}
