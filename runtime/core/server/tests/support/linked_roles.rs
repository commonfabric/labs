//! Roles whose people come from a linked field. They follow the field, as the
//! roles of a list that is given directly follow the list.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{
        FieldSource, bind_input, instance, link, link_with, only_row, open_view, pattern, text,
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
    items: {name: Confidential<string, readonly [UserRole<"title">]>}[];
};
const write = handler<void, State>((_, s) => { s.note = "the note"; });
export const Page = pattern((s: PatternState<State>) => ({
    write: write(s), note: s.note, open: s.open,
    names: s.items.map(i => i.name).join(" "), [UI]: <p>{s.open}</p>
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

/// A row for the list of an instance that is made.
fn given_row(page: &PlanLock) -> Value {
    let relation = page.relations.active["entry#Page.items"];
    let name = page.fields[&relation].active["name"];
    Value::Array(vec![Some(Value::Record(
        [(name, text("given name"))].into(),
    ))])
}

/// Who reads the note and the row that the instance got when it was made.
/// Everybody reads the open text, also if the role has nobody.
async fn readers(server: &Server, app: Space, notes: &PlanLock) -> Vec<u8> {
    let mut found = vec![];
    for who in [ANA, BEN, CARL] {
        let mut reader = server.connect(who).await;
        let open = notes.views.active["entry#Page.open"];
        let shown = read_bytes(&mut reader, app, open, vec![], None).await;
        assert!(holds(&shown, "open text"), "{who}");
        let note = notes.views.active["entry#Page.note"];
        let note = read_bytes(&mut reader, app, note, vec![], None).await;
        let names = notes.views.active["entry#Page.names"];
        let names = read_bytes(&mut reader, app, names, vec![], None).await;
        assert_eq!(
            holds(&note, "the note"),
            holds(&names, "given name"),
            "{who}"
        );
        if holds(&note, "the note") {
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
            let items = [(
                notes.exports.active["input:entry#Page.items"],
                given_row(&notes),
            )];
            let field = list.field("title");
            let made = link_with(&mut ana, space, &notes, field, 41, items).await;
            (space.0, created(&made))
        } else {
            let given = [("title", people(&[ANA])), ("items", given_row(&notes))];
            instance(&mut ana, space, &notes, 41, &given).await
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

/// Nobody reads what a role without people protects, and everything else works.
/// Ana can write the note. Who comes into the list later reads it.
#[tokio::test]
async fn a_role_without_people_opens_only_its_values_to_nobody() {
    for linked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = start(&server).await;
        let list = People::new(&server, &mut ana, space, &[], 30).await;
        let notes = pattern(&mut ana, space, NOTES, 40).await;
        let app = if linked {
            let items = [(
                notes.exports.active["input:entry#Page.items"],
                given_row(&notes),
            )];
            let field = list.field("title");
            let made = link_with(&mut ana, space, &notes, field, 41, items).await;
            (space.0, created(&made))
        } else {
            let given = [("title", people(&[])), ("items", given_row(&notes))];
            instance(&mut ana, space, &notes, 41, &given).await
        };
        assert!(readers(&server, app, &notes).await.is_empty(), "{linked}");
        invoke_unit(&mut ana, app, "write", 42).await;
        assert!(readers(&server, app, &notes).await.is_empty(), "{linked}");
        drop(ana);
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
        assert!(readers(&server, app, &notes).await.is_empty(), "{linked}");
        let mut ana = server.connect(ANA).await;
        for (n, now) in [(50, [ANA, BEN].as_slice()), (51, &[]), (52, &[ANA, BEN])] {
            if linked {
                invoke_unit(&mut ana, list.app, "swap", n).await;
            } else {
                let input = notes.exports.active["input:entry#Page.title"];
                bind_input(&mut ana, space, app.1, input, n, people(now)).await;
            }
            assert_eq!(readers(&server, app, &notes).await, now, "{linked} {n}");
        }
        server.stop().await;
    }
}

/// An instance is not made with a role whose list not everybody may read. A role
/// whose row is removed opens nothing to anybody.
#[tokio::test]
async fn a_linked_role_without_readable_people_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = start(&server).await;
    let list = People::new(&server, &mut ana, space, &[ANA], 30).await;
    let notes = pattern(&mut ana, space, NOTES, 40).await;
    let role = notes.exports.active["input:entry#Page.title"];
    let items = || {
        let input = notes.exports.active["input:entry#Page.items"];
        [(input, given_row(&notes))]
    };
    let made = link_with(&mut ana, space, &notes, list.field("hidden"), 41, items()).await;
    let Outcome::Rejected { reason } = &made.replies[0].kind else {
        panic!("{made:?}")
    };
    assert_eq!(reason.detail(), Some(&Detail::Position(role)));
    let made = link_with(&mut ana, space, &notes, list.field("title"), 42, items()).await;
    let app = (space.0, created(&made));
    invoke_unit(&mut ana, app, "write", 43).await;
    assert_eq!(readers(&server, app, &notes).await, [ANA]);
    invoke_unit(&mut ana, list.app, "clear", 44).await;
    for who in [ANA, BEN, CARL] {
        let mut reader = server.connect(who).await;
        let note = notes.views.active["entry#Page.note"];
        let shown = read_bytes(&mut reader, app, note, vec![], None).await;
        assert!(!holds(&shown, "the note"), "{who}");
    }
    server.stop().await;
}

/// Two lists of people, a value that each protects, and rows that the instance
/// gets when it is made.
const JOINED: &str = r#"
import {pattern, UI, type Confidential, type PatternState, type Principal, type UserRole}
    from "@commonfabric/pattern-language";
type Item = {name: Confidential<string, readonly [UserRole<"title">]>};
type State = {
    title: Principal[];
    editors: Principal[];
    note: Confidential<string, readonly [UserRole<"title">]>;
    plan: Confidential<string, readonly [UserRole<"editors">]>;
    items: Item[];
};
export const Page = pattern((s: PatternState<State>) => ({
    note: s.note, both: s.note + s.plan, items: s.items, [UI]: <p>{s.items.length}</p>
}));
"#;

/// A person in one of two lists reads nothing that both protect, also if both
/// were without people. Rows that the instance got when it was made open to
/// who comes into the list later, as every other value does.
#[tokio::test]
async fn a_value_of_two_roles_opens_only_to_who_is_in_both_lists() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = start(&server).await;
    let page = pattern(&mut ana, space, JOINED, 40).await;
    let given = [
        ("title", people(&[])),
        ("editors", people(&[])),
        ("note", text("the note")),
        ("plan", text(" and the plan")),
        ("items", given_row(&page)),
    ];
    let app = instance(&mut ana, space, &page, 41, &given).await;
    let input = |name: &str| page.exports.active[&format!("input:entry#Page.{name}")];
    let steps: [(_, &[u8], &[u8], &[u8]); 5] = [
        ("title", &[], &[], &[]),
        ("title", &[BEN], &[BEN], &[]),
        ("editors", &[CARL], &[BEN], &[]),
        ("editors", &[BEN, CARL], &[BEN], &[BEN]),
        ("title", &[CARL], &[CARL], &[CARL]),
    ];
    for (n, (list, now, title, both)) in (50..).zip(steps) {
        bind_input(&mut ana, space, app.1, input(list), n, people(now)).await;
        for who in [ANA, BEN, CARL] {
            let mut reader = server.connect(who).await;
            for (view, needle, allowed) in [
                ("note", "the note", title),
                ("items", "given name", title),
                ("both", "and the plan", both),
            ] {
                let view = page.views.active[&format!("entry#Page.{view}")];
                let shown = read_bytes(&mut reader, app, view, vec![], None).await;
                assert_eq!(
                    holds(&shown, needle),
                    allowed.contains(&who),
                    "{who} {needle} at {n}"
                );
            }
        }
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
