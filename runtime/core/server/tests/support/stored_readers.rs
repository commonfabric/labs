//! What a person stores in a place whose readers name `CurrentPrincipal`
//! belongs to that person, also when their agent stores it.

use super::cross_space_verbs::holds;
use super::instance_bindings::{bind_input, instance, open_view, pattern, text};
use super::*;
use commonfabric_core_compiler::PlanLock;

const BAKER: u8 = 1;
const ADA: u8 = 2;
const AGENT: u8 = 3;
const BEN: u8 = 4;

const BAKERY: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type AnyOf, type Confidential,
    type CurrentPrincipal, type Default, type PatternState, type Principal,
    type UserRole} from "@commonfabric/pattern-language";
type Person = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
interface Review { text: string }
interface State {
    baker: Principal;
    reviews: AllowListingSkip<Confidential<Default<Review[], []>,
        readonly [AnyOf<readonly [Person, UserRole<"baker">]>]>>;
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
const clear = handler<Review, State>(({text}, s) => {
    const stale = s.reviews.some(review => review.text === "Very stale");
    for (const review of s.reviews)
        if (stale && review.text === text) s.reviews.remove(review);
});
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), ask: ask(s), visit: visit(s), clear: clear(s),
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
    let outcome = attempt(server, app, who, verb, words, nonce).await;
    let committed = matches!(outcome, Outcome::Committed { .. });
    assert!(committed, "{who} {verb} {words}: {outcome:?}");
}

async fn attempt(
    server: &Server,
    app: Space,
    who: u8,
    verb: &str,
    words: &str,
    nonce: u8,
) -> Outcome {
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
    let mut frame = invoke(&mut socket, message).await;
    frame.outcomes.remove(0).kind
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
    let view = lock.views.active[&format!("entry#Page.{export}")];
    // The list is part of the page. Only a browser subscription receives
    // its rendered rows along with the page.
    let reply = if export == "[UI]" {
        let url = format!("ws://{}/ws", server.addr);
        let mut tab = socket::authenticate_url(url, who).await;
        open_view(&mut tab, subscription(app.0, app.1, view))
            .await
            .encode()
            .unwrap()
    } else {
        let mut socket = session(server, who).await;
        read_bytes(&mut socket, app, view, vec![], None).await
    };
    match ServerMessage::decode(&reply).unwrap() {
        ServerMessage::First(_) => {}
        ServerMessage::Refusal(_) if export == "wish" => {}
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
    let role = ("baker", text(&did(&id(BAKER))));
    let app = instance(&mut baker, space, &lock, 21, &[role]).await;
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
            (BAKER, [true, true, true]),
            (ADA, [true, true, false]),
            (BEN, [false, false, true]),
        ] {
            let reviews = found(&server, page, who, "[UI]", words).await;
            assert_eq!(reviews, expected, "{who}");
        }
        // An agent reads exports. Ada's page above also shows the row
        // that the agent added for her, and no row of Ben's.
        for who in [BAKER, ADA, AGENT, BEN] {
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
    let given = [
        ("baker", text(&did(&id(BAKER)))),
        ("wish", text("A new oven")),
    ];
    let app = instance(&mut baker, space, &lock, 21, &given).await;
    let page = (app, &lock);
    let input = lock.exports.active["input:entry#Page.wish"];
    for (n, words) in ["A new oven", "A larger oven"].into_iter().enumerate() {
        if n == 1 {
            // Setting the input later stores a value too.
            bind_input(&mut baker, space, app.1, input, 22, text(words)).await;
        }
        for (who, expected) in [(BAKER, true), (BEN, false)] {
            let wish = found(&server, page, who, "wish", ["A new oven", "A larger oven"]).await;
            assert_eq!(
                wish,
                [expected && n == 0, expected && n == 1],
                "{who} {words}"
            );
        }
        // The wish withholds only itself. Ben uses the rest of the instance.
        let review = ["Very stale", "Still stale"][n];
        send(&server, app, BEN, "add", review, 30 + n as u8).await;
        let reviews = found(&server, page, BEN, "[UI]", [review]).await;
        assert_eq!(reviews, [true], "{review}");
    }
    server.stop().await;
}

/// An undo can remove and restore a review shared with the baker. Another
/// writer still cannot see the review.
#[tokio::test]
async fn an_undo_keeps_the_baker_and_the_author_as_readers() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for member in [ADA, BEN] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 10 + member, grant).await;
    }
    let lock = pattern(&mut owner, space, BAKERY, 20).await;
    let role = ("baker", text(&did(&id(ADA))));
    let app = instance(&mut owner, space, &lock, 21, &[role]).await;
    send(&server, app, BAKER, "add", "Too dry", 30).await;

    for n in [31, 32] {
        let undo = event(space, n, SpaceVerbId::Undo, one([n - 1; 32]), None);
        let frame = invoke(&mut owner, undo).await;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        for who in [ADA, BAKER, BEN] {
            let reviews = found(&server, (app, &lock), who, "[UI]", ["Too dry"]).await;
            assert_eq!(reviews, [n == 32 && who != BEN], "{n} {who}");
        }
    }
    server.stop().await;
}

/// Ada may know that her review goes. She may not know what Ben wrote, so this
/// does not decide it, also for the baker who reads both reviews.
#[tokio::test]
async fn what_one_customer_wrote_does_not_remove_the_review_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut baker, space) = setup(&server).await;
    for member in [ADA, BEN] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut baker, space, 10 + member, grant).await;
    }
    let lock = pattern(&mut baker, space, BAKERY, 20).await;
    let role = ("baker", text(&did(&id(BAKER))));
    let app = instance(&mut baker, space, &lock, 21, &[role]).await;
    send(&server, app, ADA, "add", "Too dry", 30).await;
    send(&server, app, BEN, "add", "Very stale", 31).await;

    let outcome = attempt(&server, app, BAKER, "clear", "Too dry", 32).await;
    let refused =
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Policy);
    assert!(refused, "{outcome:?}");
    for (who, expected) in [
        (BAKER, [true, true]),
        (ADA, [true, false]),
        (BEN, [false, true]),
    ] {
        let words = ["Too dry", "Very stale"];
        let reviews = found(&server, (app, &lock), who, "[UI]", words).await;
        assert_eq!(reviews, expected, "{who}");
    }
    server.stop().await;
}
