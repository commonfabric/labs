//! Roles whose people come from a linked field. They follow the field, as the
//! roles of a list that is given directly follow the list.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{
        FieldSource, bind_input, instance, link, only_row, open_view, pattern, text,
    },
    observations::created,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_store::schema::outcome::Detail;

/// A list of rows that each hold two lists of people.
const PEOPLE: &str = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState,
    type Principal} from "@commonfabric/pattern-language";
type Person<P> = {type: "https://commonfabric.org/cfc/atom/User"; subject: P};
type Item = {
    title: Principal[];
    next: Principal[];
    hidden: Confidential<Principal[], readonly [Person<"ANA">]>;
};
type State = {first: Principal[]; second: Principal[]; items: Default<Item[], []>};
const add = handler<void, State>((_, s) => {
    s.items.push({title: s.first, next: s.second, hidden: s.first});
});
const swap = handler<void, State>((_, s) => {
    for (const item of s.items) {
        const title = item.title;
        item.title = item.next;
        item.next = title;
    }
});
const clear = handler<void, State>((_, s) => { for (const item of s.items) s.items.remove(item); });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), swap: swap(s), clear: clear(s), items: s.items, [UI]: <p>{s.items.length}</p>
}));
"#;

const NOTES: &str = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState, type Principal,
    type UserRole} from "@commonfabric/pattern-language";
type State = {
    title: Principal[];
    note: Confidential<Default<string, "nothing">, readonly [UserRole<"title">]>;
    open: Default<string, "open text">;
};
const write = handler<void, State>((_, s) => { s.note = "the note"; });
export const Page = pattern((s: PatternState<State>) => ({
    write: write(s), note: s.note, open: s.open, [UI]: <p>{s.open}</p>
}));
"#;

/// A list of rows with a field that the people of the linked role may read.
const PROTECTED: &str = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState, type Principal,
    type UserRole} from "@commonfabric/pattern-language";
type Item = {title: Confidential<string, readonly [UserRole<"title">]>};
type State = {title: Principal[]; items: Default<Item[], []>};
const add = handler<void, State>((_, s) => { s.items.push({title: "the note"}); });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), items: s.items, [UI]: <p>{s.items.length}</p>
}));
"#;

/// Shows a linked field.
const SHOWN: &str = r#"
import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{title: string}>) => ({
    title: s.title, [UI]: <p>{s.title}</p>
}));
"#;

const ANA: u8 = 1;
const BEN: u8 = 2;
const CARL: u8 = 3;

fn people(who: &[u8]) -> Value {
    Value::Array(who.iter().map(|&n| Some(text(&did(&id(n))))).collect())
}

/// An instance with one row, and where that row has its lists.
struct People {
    app: Space,
    lock: PlanLock,
    row: [u8; 32],
}

impl People {
    async fn new(server: &Server, ana: &mut Socket, space: Space, first: &[u8], n: u8) -> Self {
        let source = PEOPLE.replace("ANA", &did(&id(ANA)));
        let lock = pattern(ana, space, &source, n).await;
        let given = [("first", people(first)), ("second", people(&[ANA, BEN]))];
        let app = instance(ana, space, &lock, n + 1, &given).await;
        invoke_unit(ana, app, "add", n + 2).await;
        let items = lock.views.active["entry#Page.items"];
        let row = only_row(server, ana, space, (app, items)).await;
        Self { app, lock, row }
    }

    fn field(&self, name: &str) -> FieldSource {
        let relation = self.lock.relations.active["entry#Page.items"];
        FieldSource {
            instance: self.app.1,
            relation,
            row: self.row,
            field: self.lock.fields[&relation].active[name],
        }
    }
}

async fn start(server: &Server) -> (Socket, Space) {
    let (mut ana, space) = setup(server).await;
    for member in [BEN, CARL] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut ana, space, 10 + member, grant).await;
    }
    (ana, space)
}

/// Who reads the note. Everybody reads the open text while the role has people.
async fn readers(server: &Server, app: Space, notes: &PlanLock) -> Vec<u8> {
    let mut found = vec![];
    for who in [ANA, BEN, CARL] {
        let mut reader = server.connect(who).await;
        let open = notes.views.active["entry#Page.open"];
        let shown = read_bytes(&mut reader, app, open, vec![], None).await;
        assert!(holds(&shown, "open text"), "{who}");
        let note = notes.views.active["entry#Page.note"];
        if holds(
            &read_bytes(&mut reader, app, note, vec![], None).await,
            "the note",
        ) {
            found.push(who);
        }
    }
    found
}

/// Somebody who comes into the list later reads what was written before, and
/// somebody who leaves it reads nothing any more.
#[tokio::test]
async fn a_role_has_the_people_that_its_list_has_now() {
    for linked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = start(&server).await;
        let list = People::new(&server, &mut ana, space, &[ANA], 30).await;
        let notes = pattern(&mut ana, space, NOTES, 40).await;
        let app = if linked {
            let made = link(&mut ana, space, &notes, list.field("title"), 41).await;
            (space.0, created(&made))
        } else {
            instance(&mut ana, space, &notes, 41, &[("title", people(&[ANA]))]).await
        };
        // Nobody has opened a page of the instance yet.
        invoke_unit(&mut ana, app, "write", 42).await;
        assert_eq!(readers(&server, app, &notes).await, [ANA], "{linked}");
        for (n, now) in [(50, [ANA, BEN].as_slice()), (51, &[ANA]), (52, &[ANA, BEN])] {
            if linked {
                invoke_unit(&mut ana, list.app, "swap", n).await;
            } else {
                let input = notes.exports.active["input:entry#Page.title"];
                bind_input(&mut ana, space, app.1, input, n, people(now)).await;
            }
            assert_eq!(readers(&server, app, &notes).await, now, "{linked} {n}");
        }
        drop(ana);
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
        assert_eq!(readers(&server, app, &notes).await, [ANA, BEN], "{linked}");
        server.stop().await;
    }
}

/// An instance is not made with a role that has nobody, or whose list not
/// everybody may read. A role whose row is removed opens nothing to anybody.
#[tokio::test]
async fn a_linked_role_without_readable_people_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = start(&server).await;
    let empty = People::new(&server, &mut ana, space, &[], 30).await;
    let list = People::new(&server, &mut ana, space, &[ANA], 40).await;
    let notes = pattern(&mut ana, space, NOTES, 50).await;
    let role = notes.exports.active["input:entry#Page.title"];
    for (n, field) in [(51, empty.field("title")), (52, list.field("hidden"))] {
        let made = link(&mut ana, space, &notes, field, n).await;
        let Outcome::Rejected { reason } = &made.replies[0].kind else {
            panic!("{n}: {made:?}")
        };
        assert_eq!(reason.detail(), Some(&Detail::Position(role)), "{n}");
    }
    let made = link(&mut ana, space, &notes, list.field("title"), 53).await;
    let app = (space.0, created(&made));
    invoke_unit(&mut ana, app, "write", 54).await;
    assert_eq!(readers(&server, app, &notes).await, [ANA]);
    invoke_unit(&mut ana, list.app, "clear", 55).await;
    for who in [ANA, BEN, CARL] {
        let mut reader = server.connect(who).await;
        let note = notes.views.active["entry#Page.note"];
        let shown = read_bytes(&mut reader, app, note, vec![], None).await;
        assert!(!holds(&shown, "the note"), "{who}");
    }
    server.stop().await;
}

/// A page links to a field whose readers come from a list in a third instance. It
/// follows that list too, also while it is open.
#[tokio::test]
async fn a_link_to_a_protected_field_follows_the_list_of_its_readers() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = start(&server).await;
    let list = People::new(&server, &mut ana, space, &[ANA], 30).await;
    let protected = pattern(&mut ana, space, PROTECTED, 40).await;
    let made = link(&mut ana, space, &protected, list.field("title"), 41).await;
    let app = (space.0, created(&made));
    invoke_unit(&mut ana, app, "add", 42).await;
    let items = protected.views.active["entry#Page.items"];
    let relation = protected.relations.active["entry#Page.items"];
    let source = FieldSource {
        instance: app.1,
        relation,
        row: only_row(&server, &mut ana, space, (app, items)).await,
        field: protected.fields[&relation].active["title"],
    };
    let shown = pattern(&mut ana, space, SHOWN, 43).await;
    let made = link(&mut ana, space, &shown, source, 44).await;
    let page = (space.0, created(&made));
    let title = shown.views.active["entry#Page.title"];
    let steps = [
        (0, [ANA].as_slice()),
        (50, &[ANA, BEN]),
        (51, &[ANA]),
        (52, &[ANA, BEN]),
    ];
    let mut tab = server.connect(BEN).await;
    for (n, now) in steps {
        if n > 0 {
            invoke_unit(&mut ana, list.app, "swap", n).await;
        }
        if n == 51 {
            let wait = std::time::Duration::from_secs(20);
            let told = timeout(wait, tab.next()).await;
            assert!(matches!(told, Ok(Some(Ok(_)))), "{told:?}");
        }
        for who in [ANA, BEN, CARL] {
            let mut reader = server.connect(who).await;
            let read = read_bytes(&mut reader, page, title, vec![], None).await;
            assert_eq!(holds(&read, "the note"), now.contains(&who), "{who} at {n}");
        }
        if n == 50 {
            let ui = shown.views.active["entry#Page.[UI]"];
            let first = open_view(&mut tab, subscription(page.0, page.1, ui)).await;
            assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        }
    }
    drop((ana, tab));
    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    let mut ben = server.connect(BEN).await;
    let read = read_bytes(&mut ben, page, title, vec![], None).await;
    assert!(holds(&read, "the note"));
    server.stop().await;
}
