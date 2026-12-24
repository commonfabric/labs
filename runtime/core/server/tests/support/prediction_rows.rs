//! A browser gets a stored row for prediction only if its person may read every
//! field of the row. The choice says nothing about a field that the person may not
//! read.

use super::*;
use commonfabric_core_protocol::describe::Type;

const LIST: &str = r#"
import {
    handler, pattern, UI, type Confidential, type Default, type PatternState,
} from '@commonfabric/pattern-language';
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type Private<T> = Confidential<T, Owner>;
type State = { items: Default<{ rank: number; title: string; NOTE }[], []> };
const add = handler<{ note: string }, State>(({ note }, s) => { s.items.push(ITEM); });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <ul>{s.items.toSorted((a, b) => b.rank - a.rank).slice(0, 5).map((item) => <li>{item.rank}: {item.title}</li>)}</ul>,
}));
"#;

/// A branch sends the row of the page's own state and no row of a list.
const STATE: &str = r#"
import {
    handler, pattern, UI, type Confidential, type Default, type PatternState,
} from '@commonfabric/pattern-language';
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type Private<T> = Confidential<T, Owner>;
type State = { title: Default<string, "same">; NOTE };
const add = handler<{ note: string }, State>(({ note }, s) => { ITEM; });
export const Page = pattern((s: PatternState<State>) => ({ add: add(s), [UI]: <p>{s.title}</p> }));
"#;

/// A space of the first person in which the second one also reads. The first one called
/// `add` once, with this `note`.
struct List {
    server: Server,
    owner: Socket,
    page: Space,
    space: Space,
    lock: commonfabric_core_compiler::PlanLock,
    _dir: tempfile::TempDir,
}

fn source(page: &str, field: &str, item: &str) -> String {
    page.replace("NOTE", field)
        .replace("ITEM", item)
        .replace("OWNER", &did(&id(1)))
}

impl List {
    async fn start(source: &str, note: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source)];
        // Outside a branch, only the page of the space's root gets such rows.
        let (frame, lock, space) = install_instance(
            &server,
            11,
            "main.tsx",
            &modules,
            |_| Default::default(),
            true,
        )
        .await;
        let Value::Bytes(instance) = result(&frame) else {
            panic!("{frame:?}")
        };
        let page = (space.0, instance.as_slice().try_into().unwrap());
        let owner = server.connect(1).await;
        let mut list = Self {
            server,
            owner,
            page,
            space,
            lock,
            _dir: dir,
        };
        list.add(note).await;
        // The space's own position, from which `fork` starts, then includes the item.
        let promote = SpaceVerb::Grant(person(2), Role::Owner);
        commit(&mut list.owner, space, 19, promote).await;
        list
    }

    async fn add(&mut self, note: &str) {
        let describe = Describe {
            space: self.page.0,
            instance: self.page.1,
            request_id: 1,
        };
        let shape = exchange(&mut self.owner, describe.encode().unwrap()).await;
        let shape = Described::decode(&shape).unwrap();
        let verb = shape.exports.iter().find(|e| e.name == "add").unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!("{verb:?}")
        };
        let note = [(fields[0].id, Value::text(&note.into()))];
        let mut add = unit_event(&mut self.owner, self.page, "add", 5).await;
        add.arguments = arguments(&note.into()).unwrap();
        assert_eq!(result(&invoke(&mut self.owner, add).await), &Value::Unit);
    }

    async fn fork(&mut self) -> u64 {
        let mut reader = self.server.connect(2).await;
        let position = subscribe(&mut reader, self.space, 9).await.positions;
        let base = one(position.space.to_le_bytes());
        let fork = event(self.space, 20, SpaceVerbId::Branch, base, None);
        let frame = invoke(&mut self.owner, fork).await;
        let Value::Bytes(id) = result(&frame) else {
            panic!("{frame:?}")
        };
        u64::from_le_bytes(id.as_slice().try_into().unwrap())
    }

    /// The page as the browser of a person gets it, or nothing if it is refused.
    async fn opens(&self, reader: u8, branch: Option<u64>) -> Option<Delivered> {
        self.opens_with(reader, None, branch).await
    }

    /// The same for a session that has a grant to read for the first person.
    async fn opens_with(
        &self,
        reader: u8,
        grant: Option<&[u8]>,
        branch: Option<u64>,
    ) -> Option<Delivered> {
        let view = self.lock.views.active["entry#Page.[UI]"];
        let request = subscription(self.page.0, self.page.1, view);
        let request = ClientMessage::decode(&request).unwrap();
        let url = format!("ws://{}/ws", self.server.addr);
        let (mut browser, _) =
            socket::open_with_reader(url, reader, socket::browser(), grant).await;
        let bytes = exchange(&mut browser, request.encode_scoped(branch).unwrap()).await;
        let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
            return None;
        };
        assert!(first.support_rows.iter().all(|byte| *byte == 0));
        let shows = contains_value(&first.rows, Value::text(&"same".into()));
        assert!(shows, "person {reader}, branch {branch:?}");
        Some(Delivered {
            stored: u32::from_le_bytes(first.rows[..4].try_into().unwrap()),
            rows: first.rows,
            labels: first.dictionaries.labels,
        })
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Delivered {
    /// The number of stored rows, which come before the values of the page.
    stored: u32,
    rows: Vec<u8>,
    labels: Vec<u8>,
}

#[tokio::test]
async fn a_private_field_does_not_decide_which_rows_another_person_gets() {
    let mut answers = Vec::new();
    // The browser gets a row only if the page shows each value in it. The first
    // note equals the title, so the owner gets the row.
    for (note, stored) in [("same", 1), ("else", 0)] {
        let item = r#"{ rank: 1, title: "same", note }"#;
        let list = List::start(&source(LIST, "note: Private<string>", item), note).await;
        assert_eq!(list.opens(1, None).await.unwrap().stored, stored, "{note}");
        let other = list.opens(2, None).await.unwrap();
        assert_eq!(other.stored, 0, "{note}");
        answers.push(other);
        list.server.stop().await;
    }
    assert_eq!(answers[0], answers[1]);
}

/// The other person could tell from a row in their browser that it has no note.
#[tokio::test]
async fn another_person_does_not_get_a_row_that_lacks_its_private_field() {
    let item = "{ rank: 1, title: note }";
    let list = List::start(&source(LIST, "note?: Private<string>", item), "same").await;
    let own = list.opens(1, None).await.unwrap();
    let other = list.opens(2, None).await.unwrap();
    assert!(own.stored > other.stored, "{own:?}, {other:?}");
    assert_eq!(other.stored, 0, "{other:?}");
    list.server.stop().await;
}

#[tokio::test]
async fn a_branch_sends_a_row_only_to_a_person_who_may_read_each_field() {
    for (field, write) in [
        (r#"note: Private<Default<string, "none">>"#, "s.note = note"),
        ("note?: Private<string>", "s.title = note"),
    ] {
        let mut list = List::start(&source(STATE, field, write), "same").await;
        let branch = Some(list.fork().await);
        assert_eq!(list.opens(1, branch).await.unwrap().stored, 1, "{field}");
        // A branch refuses the whole page of a person who may not read the note.
        let other = list.opens(2, branch).await;
        assert!(
            other.as_ref().is_none_or(|page| page.stored == 0),
            "{field}: {other:?}"
        );
        list.server.stop().await;
    }
}

/// A session that reads for the first person gets the rows which that person gets.
#[tokio::test]
async fn a_session_gets_the_rows_of_the_person_it_reads_for() {
    for (note, stored) in [("same", 1), ("else", 0)] {
        let item = r#"{ rank: 1, title: "same", note }"#;
        let list = List::start(&source(LIST, "note: Private<string>", item), note).await;
        let own = list.opens(1, None).await.unwrap();
        let grant = super::observations::read_grant(11, false);
        let session = list.opens_with(2, Some(&grant), None).await.unwrap();
        assert_eq!(session.stored, stored, "{note}");
        assert_eq!(session, own, "{note}");
        list.server.stop().await;
    }
}
