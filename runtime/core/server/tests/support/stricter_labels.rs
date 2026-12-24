//! An update that makes a label stricter writes nothing into stored rows. Each
//! way of reading adds the installed label, so it closes those rows as well.

use super::*;

const SHELF: &str = r#"
import {
    handler, pattern, searchText, UI, type PatternState, type Default, type Confidential, type Text,
} from '@commonfabric/pattern-language';
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type State = {
    title: Default<string, "empty">;
    body: Default<Text, "abc">;
    items: Default<{ rank: number; text: string }[], []>;
};
const add = handler<void, State>((_, s) => {
    s.title = "alpha";
    s.items.push({ rank: 1, text: "alpha" });
});
export const Shelf = pattern((s: PatternState<State>) => ({
    add: add(s),
    title: s.title,
    all: s.items.map(item => item.text),
    window: s.items.toSorted((a, b) => a.rank - b.rank).slice(0, 5).map(item => item.text),
    matching: s.items.filter(item => item.text === "alpha").length,
    found: searchText(s.items, "alpha", { fields: item => [item.text] }).map(hit => hit.score),
    count: s.items.length,
    [UI]: <cf-code-editor $value={s.body} />,
}));
"#;

const TITLE: (&str, &str) = (
    r#"title: Default<string, "empty">;"#,
    r#"title: Confidential<Default<string, "empty">, Owner>;"#,
);
const BODY: (&str, &str) = (
    r#"body: Default<Text, "abc">;"#,
    r#"body: Confidential<Default<Text, "abc">, Owner>;"#,
);
const TEXT: (&str, &str) = ("text: string }", "text: Confidential<string, Owner> }");
const ITEMS: (&str, &str) = (
    "items: Default<{ rank: number; text: string }[], []>;",
    "items: Confidential<Default<{ rank: number; text: string }[], []>, Owner>;",
);

/// `Shelf` in one space, and `Book`, which refers to it, in another. The second
/// person can write in both.
struct Shelf {
    server: Server,
    owner: Socket,
    other: Socket,
    shelf: Space,
    space: Space,
    lock: commonfabric_core_compiler::PlanLock,
    book: Space,
    book_lock: commonfabric_core_compiler::PlanLock,
    _dir: tempfile::TempDir,
}

impl Shelf {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let instance = |space: Space, frame: &FrameMessage| -> Space {
            let Value::Bytes(bytes) = result(frame) else {
                panic!("{frame:?}")
            };
            (space.0, bytes.as_slice().try_into().unwrap())
        };
        let install = |number, source| {
            let server = &server;
            async move {
                let modules = [("main.tsx", source)];
                let bindings = |_: &_| Default::default();
                install_instance(server, number, "main.tsx", &modules, bindings, false).await
            }
        };
        let (frame, lock, space) = install(11, SHELF).await;
        let shelf = instance(space, &frame);
        let (frame, book_lock, target) = install(10, BOOK).await;
        let book = instance(target, &frame);
        let mut owner = server.connect(1).await;
        invoke_unit(&mut owner, shelf, "add", 5).await;
        Self {
            owner,
            other: server.connect(2).await,
            server,
            shelf,
            space,
            lock,
            book,
            book_lock,
            _dir: dir,
        }
    }

    fn view(&self, name: &str) -> u32 {
        self.lock.views.active[&format!("entry#Shelf.{name}")]
    }

    async fn fork(&mut self, n: u8) -> u64 {
        let position = subscribe(&mut self.other, self.space, 9).await.positions;
        let base = one(position.space.to_le_bytes());
        let fork = event(self.space, n, SpaceVerbId::Branch, base, None);
        let frame = invoke(&mut self.other, fork).await;
        let Value::Bytes(id) = result(&frame) else {
            panic!("{frame:?}")
        };
        u64::from_le_bytes(id.as_slice().try_into().unwrap())
    }

    /// Saves the source with stricter labels. Returns the notices.
    async fn restrict(&mut self, rules: &[(&str, &str)]) -> Vec<String> {
        let source = rules.iter().fold(SHELF.to_owned(), |source, (from, to)| {
            assert!(source.contains(from));
            source.replace(from, to)
        });
        let message = SourceMessage::SavePattern {
            request_id: 4,
            space: self.space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &did(&id(1))))].into(),
                lock: Some(self.lock.to_json().unwrap().into_bytes()),
            },
        };
        let options = options(30, Condition::ExpectedRevision(1));
        let (saved, _) = save_message(&mut self.owner, message, options).await;
        let SaveResult::Accepted { diagnostics, .. } = saved else {
            panic!("{saved:?}")
        };
        diagnostics.into_iter().map(|d| d.message).collect()
    }
}

#[tokio::test]
async fn a_stricter_label_closes_stored_rows_on_a_page() {
    for (rules, closed) in [
        (&[TITLE][..], &["title"][..]),
        (&[BODY], &["[UI]"]),
        (&[TEXT], &["all", "window", "matching", "found"]),
        (&[ITEMS], &["all", "window", "matching", "found", "count"]),
    ] {
        let mut shelf = Shelf::start().await;
        let views = [
            "title", "[UI]", "all", "window", "matching", "found", "count",
        ];
        for name in views {
            let view = shelf.view(name);
            let before = rows(&mut shelf.other, shelf.shelf, view, None).await;
            assert!(!before.is_empty(), "{name}");
        }
        shelf.restrict(rules).await;
        for name in views {
            let (view, app) = (shelf.view(name), shelf.shelf);
            rows(&mut shelf.owner, app, view, None).await;
            if closed.contains(&name) {
                assert_hidden(&mut shelf.other, app, view).await;
            } else {
                rows(&mut shelf.other, app, view, None).await;
            }
        }
        shelf.server.stop().await;
    }
}

#[tokio::test]
async fn a_stricter_label_closes_stored_rows_on_branches() {
    let mut shelf = Shelf::start().await;
    // Only an owner forks a branch.
    let promote = SpaceVerb::Grant(person(2), Role::Owner);
    commit(&mut shelf.owner, shelf.space, 19, promote).await;
    let earlier = shelf.fork(20).await;
    let app = shelf.shelf;
    let views = ["title", "all"].map(|name| shelf.view(name));
    for view in views {
        assert_value(
            &rows(&mut shelf.other, app, view, Some(earlier)).await,
            Value::text(&"alpha".into()),
        );
    }
    shelf.restrict(&[TITLE, TEXT]).await;
    let later = shelf.fork(21).await;
    for branch in [earlier, later] {
        for view in views {
            let answer = read(&mut shelf.other, app, view, vec![], Some(branch)).await;
            assert!(
                matches!(answer, ServerMessage::Refusal(_)),
                "{view} on {branch}: {answer:?}"
            );
        }
    }
    shelf.server.stop().await;
}

#[tokio::test]
async fn a_stricter_label_closes_stored_rows_for_another_space() {
    use commonfabric_core_protocol::argument::{Argument, encode_arguments};
    use commonfabric_core_protocol::describe::Type;
    let mut shelf = Shelf::start().await;
    let describe = Describe {
        request_id: 1,
        space: shelf.book.0,
        instance: shelf.book.1,
    };
    let bytes = exchange(&mut shelf.other, describe.encode().unwrap()).await;
    let described = Described::decode(&bytes).unwrap();
    let call = |name: &str, n| {
        let verb = described.exports.iter().find(|e| e.name == name).unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!()
        };
        let piece = Argument::ExternalInstance {
            space: shelf.shelf.0,
            instance: shelf.shelf.1,
        };
        let bytes = encode_arguments(&[(fields[0].id, piece)].into()).unwrap();
        let mut message = event(shelf.book, n, SpaceVerbId::Leave, bytes, None);
        message.handler = verb.id;
        message.plan = Some(described.plan_hash.0);
        message
    };
    let calls = [call("append", 5), call("copy", 6), call("copy", 7)];
    let address = format!(
        "cf://{}/{}/cfrow1:{}",
        shelf.server.addr,
        did(&shelf.shelf.0),
        hex::encode(shelf.shelf.1)
    );
    assert!(matches!(
        lookup_address(&mut shelf.other, address).await,
        Resolved::Found { .. }
    ));
    let [append, before, after] = calls;
    for message in [append, before] {
        let frame = invoke(&mut shelf.other, message).await;
        assert_eq!(result(&frame), &Value::Unit);
    }
    let titles = shelf.book_lock.views.active["entry#Book.titles"];
    assert_value(
        &rows(&mut shelf.other, shelf.book, titles, None).await,
        Value::text(&"alpha".into()),
    );

    shelf.restrict(&[TITLE]).await;
    assert_value(
        &rows(&mut shelf.owner, shelf.book, titles, None).await,
        Value::text(&"alpha".into()),
    );
    assert_hidden(&mut shelf.other, shelf.book, titles).await;
    let frame = invoke(&mut shelf.other, after).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Refused { .. }),
        "{frame:?}"
    );
    shelf.server.stop().await;
}

/// A new field with a label starts with the default of its declaration in rows
/// that are already stored.
#[tokio::test]
async fn a_save_adds_a_private_field_to_stored_rows() {
    let mut shelf = Shelf::start().await;
    let (field, value) = (
        r#"text: string; price: Confidential<Default<number, 3>, Owner> }"#,
        "s.items.map(item => item.price)",
    );
    shelf
        .restrict(&[
            ("text: string }", field),
            ("s.items.map(item => item.text)", value),
        ])
        .await;
    let (app, view) = (shelf.shelf, shelf.view("all"));
    assert_value(
        &rows(&mut shelf.owner, app, view, None).await,
        Value::Number(3f64.to_bits()),
    );
    assert_hidden(&mut shelf.other, app, view).await;
    shelf.server.stop().await;
}

/// `CurrentPrincipal` in a declaration is whoever reads, so such a rule closes
/// no stored row. The save says so.
#[tokio::test]
async fn a_save_tells_that_a_rule_for_the_current_person_leaves_stored_rows_open() {
    let owner = r#"subject: "OWNER""#;
    let current = r#"subject: CurrentPrincipal"#;
    let import = (
        "type Confidential, type Text,",
        "type Confidential, type CurrentPrincipal, type Text,",
    );
    for (rules, expected) in [
        (vec![TITLE], vec![]),
        (
            vec![import, (owner, current), TITLE, ITEMS],
            vec!["title", "items"],
        ),
    ] {
        let mut shelf = Shelf::start().await;
        let notices = shelf.restrict(&rules).await;
        assert_eq!(notices.len(), expected.len(), "{notices:?}");
        for name in expected {
            assert!(
                notices
                    .iter()
                    .any(|n| n.contains(&format!("{name}`"))
                        && n.contains("stay as readable as before")),
                "{notices:?}"
            );
        }
        let (app, view) = (shelf.shelf, shelf.view("all"));
        assert_value(
            &rows(&mut shelf.other, app, view, None).await,
            Value::text(&"alpha".into()),
        );
        shelf.server.stop().await;
    }
}
