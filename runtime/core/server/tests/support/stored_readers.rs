//! What a person stores in a place whose readers name `CurrentPrincipal`
//! belongs to that person, also when their agent stores it.

use super::cross_space_verbs::holds;
use super::instance_bindings::{bind_input, instance, pattern, text};
use super::part_lookups::{Tab, paints};
use super::*;
use commonfabric_core_compiler::PlanLock;

const BAKER: u8 = 1;
const ADA: u8 = 2;
const AGENT: u8 = 3;
const BEN: u8 = 4;

const BAKERY: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type Confidential,
    type CurrentPrincipal, type Default, type PatternState} from "@commonfabric/pattern-language";
type Person = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
interface Review { text: string }
interface State {
    reviews: AllowListingSkip<Confidential<Default<Review[], []>, readonly [Person]>>;
    wish: Confidential<Default<string, "Nothing yet">, readonly [Person]>;
    visits: Default<number, 0>;
}
const add = handler<Review, State>(({text}, s) => {
    s.reviews.push({text});
    s.visits = s.visits + 1;
});
const ask = handler<Review, State>(({text}, s) => {
    s.wish = text;
    s.visits = s.visits + 1;
});
const visit = handler<Review, State>((_, s) => { s.visits = s.visits + 1; });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), ask: ask(s), visit: visit(s),
    [UI]: <ul>{listWithSkip(s.reviews).map(review => <li>{review.text}</li>)}</ul>,
    wish: s.wish,
    visits: s.visits + 0
}));
"#;

/// Opens the session of a person, or of Ada's agent.
async fn session(server: &Server, who: u8) -> Socket {
    if who != AGENT {
        return server.connect(who).await;
    }
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(ADA),
        key(AGENT).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (socket, control) = server.open(AGENT, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    socket
}

async fn send(server: &Server, app: Space, who: u8, verb: &str, words: &str, nonce: u8) {
    use commonfabric_core_protocol::describe::Type;
    let mut socket = session(server, who).await;
    let mut message = unit_event(&mut socket, app, verb, nonce).await;
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    };
    let described = exchange(&mut socket, describe.encode().unwrap()).await;
    let described = Described::decode(&described).unwrap();
    let export = described.exports.iter().find(|e| e.name == verb).unwrap();
    let Some(Type::Record(fields)) = &export.event else {
        panic!("{export:?}")
    };
    message.arguments = arguments(&[(fields[0].id, text(words))].into()).unwrap();
    let frame = invoke(&mut socket, message).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{who} {verb} {words}: {frame:?}"
    );
}

/// Which of `words` this reader gets with an export. A reader who may not have
/// the export gets none.
async fn found<const N: usize>(
    server: &Server,
    (app, lock): (Space, &PlanLock),
    who: u8,
    export: &str,
    words: [&str; N],
) -> [bool; N] {
    let mut socket = session(server, who).await;
    let view = lock.views.active[&format!("entry#Page.{export}")];
    let reply = read_bytes(&mut socket, app, view, vec![], None).await;
    match ServerMessage::decode(&reply).unwrap() {
        ServerMessage::First(_) | ServerMessage::Refusal(_) => {}
        reply => panic!("{who} {export}: {reply:?}"),
    }
    words.map(|word| holds(&reply, word))
}

#[tokio::test]
async fn a_value_in_a_private_place_belongs_to_the_person_who_stored_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut baker, space) = setup(&server).await;
    for member in [ADA, BEN] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut baker, space, 10 + member, grant).await;
    }
    let lock = pattern(&mut baker, space, BAKERY, 20).await;
    let app = instance(&mut baker, space, &lock, 21, &[]).await;
    drop(baker);

    let page = (app, &lock);
    // Nobody stored the default of the pattern, so everybody reads it.
    let nothing = ["Nothing yet"];
    assert_eq!(found(&server, page, BEN, "wish", nothing).await, [true]);

    send(&server, app, ADA, "add", "Too dry", 30).await;
    send(&server, app, AGENT, "add", "Crumbly", 31).await;
    send(&server, app, BEN, "add", "Very stale", 32).await;
    send(&server, app, ADA, "ask", "Rye bread", 33).await;
    send(&server, app, AGENT, "ask", "Spelt bread", 34).await;
    // Ben writes the row that holds the wish, and does not touch the wish.
    send(&server, app, BEN, "visit", "", 35).await;

    // The labels are stored, so a restart changes nothing.
    for _ in 0..2 {
        let words = ["Too dry", "Crumbly", "Very stale"];
        for (who, expected) in [
            (BAKER, [false, false, false]),
            (ADA, [true, true, false]),
            (AGENT, [true, true, false]),
            (BEN, [false, false, true]),
        ] {
            let reviews = found(&server, page, who, "[UI]/list/0", words).await;
            assert_eq!(reviews, expected, "{who}");
            let wish = found(&server, page, who, "wish", ["Spelt bread"]).await;
            assert_eq!(wish, [matches!(who, ADA | AGENT)], "{who}");
        }
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }

    // Whoever writes a field last has it.
    send(&server, app, BEN, "ask", "Oat bread", 36).await;
    for (who, expected) in [(BEN, true), (ADA, false)] {
        let wish = found(&server, page, who, "wish", ["Oat bread"]).await;
        assert_eq!(wish, [expected], "{who}");
    }
    server.stop().await;
}

/// The person who installs a pattern stores the values that they give it.
#[tokio::test]
async fn a_value_given_at_the_installation_belongs_to_the_installer() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut baker, space) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(BEN), Role::Writer);
    commit(&mut baker, space, 10, grant).await;
    let lock = pattern(&mut baker, space, BAKERY, 20).await;
    let given = [("wish", text("A new oven"))];
    let app = instance(&mut baker, space, &lock, 21, &given).await;
    let page = (app, &lock);
    let input = lock.exports.active["input:entry#Page.wish"];
    for (n, words) in ["A new oven", "A larger oven"].into_iter().enumerate() {
        if n == 1 {
            // Setting the input later stores a value too.
            bind_input(&mut baker, space, app.1, input, 22, text(words)).await;
        }
        for (who, expected) in [(BAKER, true), (BEN, false)] {
            let wish = found(&server, page, who, "wish", [words]).await;
            assert_eq!(wish, [expected], "{who} {words}");
        }
        // The wish withholds only itself. Ben uses the rest of the instance.
        let review = ["Very stale", "Still stale"][n];
        send(&server, app, BEN, "add", review, 30 + n as u8).await;
        let reviews = found(&server, page, BEN, "[UI]/list/0", [review]).await;
        assert_eq!(reviews, [true], "{review}");
    }
    server.stop().await;
}

/// Each place that names the acting person as its reader, with a page that shows
/// what one member stores there.
#[tokio::test]
async fn another_member_does_not_get_what_a_person_stored_for_themselves() {
    const PAGE: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type Confidential,
    type CurrentPrincipal, type Default, type PatternState} from "@commonfabric/pattern-language";
type Me = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface State { kept: PLACE }
const add = handler<{text: string}, State>(({text}, s) => { STORE });
export const Page = pattern((s: PatternState<State>) => ({add: add(s), [UI]: <main><p>Open</p>SHOW</main>}));
"#;
    let list = "<ul>{LIST.map(r => <li>{r.text}</li>)}</ul>";
    let cases = [
        (
            "list",
            "AllowListingSkip<Confidential<Default<{text: string}[], []>, Me>>",
            "s.kept.push({text});",
            list.replace("LIST", "listWithSkip(s.kept)"),
        ),
        (
            "field of a shared list",
            "Default<{name: string; text: Confidential<string, Me>}[], []>",
            "s.kept.push({name: \"row\", text});",
            list.replace("LIST", "s.kept"),
        ),
        (
            "field",
            "Confidential<Default<string, \"none\">, Me>",
            "s.kept = text;",
            "<p>{s.kept}</p>".into(),
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for member in [ADA, BEN] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 10 + member, grant).await;
    }
    for (nonce, (case, place, store, show)) in (20..).step_by(3).zip(cases) {
        let source = PAGE
            .replace("PLACE", place)
            .replace("STORE", store)
            .replace("SHOW", &show);
        let lock = pattern(&mut owner, space, &source, nonce).await;
        let app = instance(&mut owner, space, &lock, nonce + 1, &[]).await;
        send(&server, app, ADA, "add", "a secret", nonce + 2).await;
        for who in [BAKER, ADA, BEN] {
            let url = format!("ws://{}/ws", server.addr);
            let mut reader = socket::authenticate_url(url.clone(), who).await;
            let view = lock.views.active["entry#Page.[UI]"];
            let first = open_view(&mut reader, subscription(app.0, app.1, view)).await;
            let sent = first.encode().unwrap();
            assert_eq!(paints(&sent, "a secret"), who == ADA, "{case}, {who}");
            // A field that a person may not read refuses their whole page. A
            // list that omits such rows does not.
            let opens = matches!(first, ServerMessage::First(_));
            assert_eq!(opens, who == ADA || case == "list", "{case}, {who}");
            if opens {
                let reader = socket::authenticate_url(url, who).await;
                let (_, painted) = Tab::show(reader, case, app, &lock).await;
                assert!(paints(&painted, "Open"), "{case}, {who}");
                assert_eq!(paints(&painted, "a secret"), who == ADA, "{case}, {who}");
            }
        }
    }
    server.stop().await;
}
