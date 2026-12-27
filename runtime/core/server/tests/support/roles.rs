//! Who reads what a role protects while people come into its list and leave it.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{bind_input, instance, pattern, text},
    *,
};
use commonfabric_core_compiler::PlanLock;

/// A note and a list that a role protects, and a text for everybody.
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

const ANA: u8 = 1;
const BEN: u8 = 2;
const CARL: u8 = 3;

fn people(who: &[u8]) -> Value {
    Value::Array(who.iter().map(|&n| Some(text(&did(&id(n))))).collect())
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
/// somebody who leaves it reads nothing any more. Nobody reads the note while the
/// list has nobody, and Ana can still write it.
#[tokio::test]
async fn a_role_has_the_people_that_its_list_has_now() {
    for first in [&[ANA][..], &[]] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Server::start(dir.path(), 99).await;
        let (mut ana, space) = start(&server).await;
        let notes = pattern(&mut ana, space, NOTES, 40).await;
        let given = [("title", people(first)), ("items", given_row(&notes))];
        let app = instance(&mut ana, space, &notes, 41, &given).await;
        // Nobody has opened a page of the instance yet.
        invoke_unit(&mut ana, app, "write", 42).await;
        assert_eq!(readers(&server, app, &notes).await, first);
        drop(ana);
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
        assert_eq!(readers(&server, app, &notes).await, first);
        let mut ana = server.connect(ANA).await;
        let input = notes.exports.active["input:entry#Page.title"];
        let lists: [&[u8]; 4] = [&[ANA, BEN], &[], &[CARL], &[ANA, BEN]];
        for (n, now) in (50..).zip(lists) {
            bind_input(&mut ana, space, app.1, input, n, people(now)).await;
            assert_eq!(readers(&server, app, &notes).await, now, "{first:?} {n}");
        }
        drop(ana);
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
        assert_eq!(readers(&server, app, &notes).await, [ANA, BEN], "{first:?}");
        server.stop().await;
    }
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
    note: s.note, both: s.note + s.plan,
    names: s.items.map(i => i.name).join(" "), [UI]: <p>{s.items.length}</p>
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
                ("names", "given name", title),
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

/// Rows that name the person who created them, beside a role and as its
/// alternative.
const MIXED: &str = r#"
import {pattern, UI, type AnyOf, type Confidential, type CurrentPrincipal, type PatternState,
    type Principal, type UserRole} from "@commonfabric/pattern-language";
type Me = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
type State = {
    title: Principal[];
    either: {name: Confidential<string, readonly [AnyOf<readonly [Me, UserRole<"title">]>]>}[];
    both: {name: Confidential<string, readonly [Me, UserRole<"title">]>}[];
};
export const Page = pattern((s: PatternState<State>) => ({
    either: s.either.map(i => i.name).join(" "), both: s.both.map(i => i.name).join(" "),
    [UI]: <p>{s.title.length}</p>
}));
"#;

/// A session of an agent that may only read for `person`. It is sent private
/// values, or only what everyone may read.
pub(super) async fn agent(server: &Server, person: u8, private: bool) -> Socket {
    let scope = Scope {
        role: Ceiling::Reader,
        reads: (!private).then(Vec::new),
        ..Scope::ALL
    };
    agent_with(server, person, scope).await
}

/// A session of an agent with this part of the person's access.
pub(super) async fn agent_with(server: &Server, person: u8, scope: Scope) -> Socket {
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(person),
        key(7).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope,
        start,
        Some(start + 55_000),
    );
    let chain = vec![link.unwrap().encode().unwrap()];
    let (socket, control) = server.open(7, chain).await;
    assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
    socket
}

/// A row that an instance gets when it is made keeps its creator among its
/// readers. Another member does not take their place. An agent reads what its
/// person reads, within its grant.
#[tokio::test]
async fn a_row_from_the_creation_keeps_the_person_who_created_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = start(&server).await;
    let page = pattern(&mut ana, space, MIXED, 40).await;
    let row = |list: &str| {
        let relation = page.relations.active[&format!("entry#Page.{list}")];
        let name = page.fields[&relation].active["name"];
        let fields = [(name, text("given name"))].into();
        Value::Array(vec![Some(Value::Record(fields))])
    };
    // Who reads each list, if the role has these people from the start.
    let cases: [(&[u8], &[u8], &[u8]); 3] = [
        (&[], &[ANA], &[]),
        (&[ANA, BEN], &[ANA, BEN], &[ANA]),
        (&[BEN], &[ANA, BEN], &[]),
    ];
    for (n, (role, either, both)) in (41..).zip(cases) {
        let given = [
            ("title", people(role)),
            ("either", row("either")),
            ("both", row("both")),
        ];
        let app = instance(&mut ana, space, &page, n, &given).await;
        let readers = [
            (ANA, true, server.connect(ANA).await),
            (BEN, true, server.connect(BEN).await),
            (CARL, true, server.connect(CARL).await),
            (ANA, true, agent(&server, ANA, true).await),
            (BEN, true, agent(&server, BEN, true).await),
            (CARL, true, agent(&server, CARL, true).await),
            (ANA, false, agent(&server, ANA, false).await),
            (BEN, false, agent(&server, BEN, false).await),
        ];
        for (n, (who, private, mut reader)) in readers.into_iter().enumerate() {
            for (list, allowed) in [("either", either), ("both", both)] {
                let view = page.views.active[&format!("entry#Page.{list}")];
                let shown = read_bytes(&mut reader, app, view, vec![], None).await;
                let read = holds(&shown, "given name");
                let expected = private && allowed.contains(&who);
                assert_eq!(read, expected, "{role:?} reader {n} {list}");
            }
        }
    }
    server.stop().await;
}
