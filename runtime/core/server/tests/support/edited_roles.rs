//! Who reads the values for a role after somebody changes its people.

use std::time::Duration;

use commonfabric_core_compiler::PlanLock;

use super::{
    cross_space_verbs::holds,
    instance_bindings::{bind_input, instance, open, open_view, pattern, text},
    *,
};

/// The bakers can change in a handler, and whoever may administer the instance
/// can give it other ones.
const BAKERY: &str = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState,
    type Principal, type UserRole} from "@commonfabric/pattern-language";
type Bakers = readonly [UserRole<"bakers">];
type State = {
    bakers: Principal[];
    notes: Default<{text: Confidential<string, Bakers>}[], []>;
};
const first = handler<void, State>((_, s) => { s.notes.push({text: "the first note"}); });
const second = handler<void, State>((_, s) => { s.notes.push({text: "the second note"}); });
const later = handler<void, State>((_, s) => { s.notes.push({text: "the later note"}); });
const join = handler<void, State>((_, s, {issuer}) => { s.bakers = [...s.bakers, issuer]; });
const alone = handler<void, State>((_, s, {issuer}) => { s.bakers = [issuer]; });
export const Page = pattern((s: PatternState<State>) => ({
    first: first(s), second: second(s), later: later(s), join: join(s), alone: alone(s),
    size: s.bakers.length === 1 ? "one baker" : s.bakers.length === 2 ? "two bakers" : "three bakers",
    shown: s.notes.map(note => note.text).join(" "),
    [UI]: <div>{s.notes.map(note => <p>{note.text}</p>)}</div>
}));
"#;

const ANA: u8 = 1;
const BEN: u8 = 2;
const CARL: u8 = 3;

fn people(who: &[u8]) -> Value {
    Value::Array(who.iter().map(|&n| Some(text(&did(&id(n))))).collect())
}

/// What one person gets of a note on a new page, in an export and in one read.
async fn gets(server: &Server, who: u8, app: Space, page: &PlanLock, note: &str) -> [bool; 3] {
    let shown = page.views.active["entry#Page.shown"];
    let mut reader = server.connect(who).await;
    let once = read_bytes(&mut reader, app, shown, vec![], None).await;
    let mut reader = server.connect(who).await;
    let export = exchange(&mut reader, subscription(app.0, app.1, shown)).await;
    let reply = open(server, who, app, page).await.encode().unwrap();
    [&reply, &export, &once].map(|bytes| holds(bytes, note))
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
    for member in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut ana, space, 10 + member, grant).await;
    }
    let page = pattern(&mut ana, space, BAKERY, 20).await;
    let bakers = page.exports.active["input:entry#Page.bakers"];
    let given = [("bakers", people(&[ANA, BEN]))];
    let app = instance(&mut ana, space, &page, 21, &given).await;
    invoke_unit(&mut ana, app, "first", 22).await;

    let mut results = vec![];
    let everywhere = [true; 3];
    let nowhere = [false; 3];
    let size = page.views.active["entry#Page.size"];
    let note = "the first note";
    let ben = gets(&server, BEN, app, &page, note).await;
    results.push(("Ben, a baker", ben, everywhere));
    let carl = gets(&server, CARL, app, &page, note).await;
    results.push(("Carl, before joining", carl, nowhere));

    let view = page.views.active["entry#Page.[UI]"];
    let address = format!("ws://{}/ws", server.addr);
    let mut open_page = socket::authenticate_url(address, BEN).await;
    open_view(&mut open_page, subscription(app.0, app.1, view)).await;

    match change {
        Change::Handler => {
            let mut carl = server.connect(CARL).await;
            invoke_unit(&mut carl, app, "join", 23).await;
        }
        Change::Binding => {
            bind_input(
                &mut ana,
                space,
                app.1,
                bakers,
                23,
                people(&[ANA, BEN, CARL]),
            )
            .await;
        }
    }
    let count = read_bytes(&mut ana, app, size, vec![], None).await;
    assert!(holds(&count, "three bakers"), "{change:?}");
    let carl = gets(&server, CARL, app, &page, note).await;
    results.push(("Carl, after joining", carl, everywhere));

    // The page of a baker goes on when another one joins.
    invoke_unit(&mut ana, app, "second", 26).await;
    let live = holds(&received(&mut open_page).await, "the second note");
    results.push(("Ben's open page, a baker", [live; 3], everywhere));
    match change {
        Change::Handler => invoke_unit(&mut ana, app, "alone", 24).await,
        Change::Binding => {
            bind_input(&mut ana, space, app.1, bakers, 24, people(&[ANA])).await;
        }
    }
    let count = read_bytes(&mut ana, app, size, vec![], None).await;
    assert!(holds(&count, "one baker"), "{change:?}");
    invoke_unit(&mut ana, app, "later", 25).await;
    let live = holds(&received(&mut open_page).await, "the later note");
    results.push(("Ben's open page, after leaving", [live; 3], nowhere));
    for note in [note, "the later note"] {
        let ben = gets(&server, BEN, app, &page, note).await;
        results.push(("Ben, after leaving", ben, nowhere));
    }

    drop((ana, open_page));
    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    let ben = gets(&server, BEN, app, &page, note).await;
    results.push(("Ben, after a restart", ben, nowhere));
    let ana = gets(&server, ANA, app, &page, note).await;
    results.push(("Ana, after a restart", ana, everywhere));
    server.stop().await;

    let mut wrong = vec![];
    for (name, found, expected) in results {
        println!("ROLE {change:?}: {name}: new page, export, one read: {found:?}");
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
