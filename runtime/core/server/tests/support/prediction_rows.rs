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
        let owner = &mut self.owner;
        Self::add_from(owner, self.page, note, 5).await;
    }

    async fn add_from(socket: &mut Socket, page: Space, note: &str, nonce: u8) {
        let describe = Describe {
            space: page.0,
            instance: page.1,
            request_id: 1,
        };
        let shape = exchange(socket, describe.encode().unwrap()).await;
        let shape = Described::decode(&shape).unwrap();
        let verb = shape.exports.iter().find(|e| e.name == "add").unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!("{verb:?}")
        };
        let note = [(fields[0].id, Value::text(&note.into()))];
        let mut add = unit_event(socket, page, "add", nonce).await;
        add.arguments = arguments(&note.into()).unwrap();
        assert_eq!(result(&invoke(socket, add).await), &Value::Unit);
    }

    /// A branch of this person. Nobody else can open its pages.
    async fn fork(&self, person: u8) -> u64 {
        let mut socket = self.server.connect(person).await;
        let position = subscribe(&mut socket, self.space, 9).await.positions;
        let base = one(position.space.to_le_bytes());
        let fork = event(self.space, 20 + person, SpaceVerbId::Branch, base, None);
        let frame = invoke(&mut socket, fork).await;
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

impl Delivered {
    /// The position of the first stored row in its list. The relation, the ID,
    /// the version and the label of the row come before it.
    fn position(&self) -> Option<u64> {
        let (present, rest) = self.rows[4 + 4 + 32 + 8 + 4..].split_first()?;
        let position = rest.first_chunk().filter(|_| *present == 1)?;
        Some(u64::from_le_bytes(*position))
    }

    /// The same with zeros for each row ID, because no two spaces share one.
    fn without_ids(mut self) -> Self {
        for id in ids(&self.rows) {
            while let Some(at) = self.rows.windows(id.len()).position(|v| v == id) {
                self.rows[at..at + id.len()].fill(0);
            }
        }
        self
    }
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
        answers.push(other.without_ids());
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
    // The state lacks its private note, or has one that equals the title.
    for item in ["s.title = note", "s.note = note"] {
        let list = List::start(&source(STATE, "note?: Private<string>", item), "same").await;
        for (person, stored) in [(1, 1), (2, 0)] {
            let branch = list.fork(person).await;
            let page = list.opens(person, Some(branch)).await.unwrap();
            assert_eq!(page.stored, stored, "{item}, person {person}: {page:?}");
        }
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

/// Each person sees only the rows that they added. How many rows of other people
/// came first is not for them to know. A page gets stored rows for a list that it
/// shows in part, and the hidden rows come after that part.
#[tokio::test]
async fn a_row_does_not_tell_how_many_hidden_rows_come_before_it() {
    let source = r#"
import {
    handler, pattern, UI, type Confidential, type CurrentPrincipal, type Default, type PatternState,
} from '@commonfabric/pattern-language';
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = { items: Confidential<Default<{ rank: number; title: string }[], []>, Own> };
const add = handler<{ title: Confidential<string, Own> }, State>(({ title }, s) => {
    if (title !== "") s.items.push({ rank: title === "same" ? 1 : 0, title });
});
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <ul>{s.items.toSorted((a, b) => b.rank - a.rank).slice(0, 1).map((item) => <li>{item.rank}: {item.title}</li>)}</ul>,
}));
"#;
    let mut positions = Vec::new();
    for hidden in [1, 3] {
        let mut list = List::start(source, "secret").await;
        for nonce in 1..hidden {
            List::add_from(&mut list.owner, list.page, "secret", 40 + nonce).await;
        }
        let mut other = list.server.connect(2).await;
        List::add_from(&mut other, list.page, "same", 50).await;
        let page = list
            .opens(2, None)
            .await
            .expect("the page of the second person");
        assert!(!contains_value(&page.rows, Value::text(&"secret".into())));
        assert_eq!(page.stored, 1, "{page:?}");
        positions.push(page.position());
        list.server.stop().await;
    }
    assert_eq!(positions[0], positions[1]);
}

/// A row of somebody else that is gone again leaves no trace in the rows after it.
/// The browser computes this list itself, so its page gets the stored rows.
#[tokio::test]
async fn a_row_does_not_tell_that_a_hidden_row_was_removed_before_it() {
    let source = r#"
import {
    handler, pattern, UI, type Confidential, type CurrentPrincipal, type Default, type PatternState,
} from '@commonfabric/pattern-language';
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = { items: Confidential<Default<{ title: string }[], []>, Own> };
const add = handler<{ title: Confidential<string, Own> }, State>(({ title }, s) => {
    if (title !== "") s.items.push({ title });
});
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <ul>{s.items.map((item) => <li>{item.title}</li>)}</ul>,
}));
"#;
    let mut positions = Vec::new();
    for hidden in ["", "secret"] {
        let mut list = List::start(source, hidden).await;
        let mut other = list.server.connect(2).await;
        List::add_from(&mut other, list.page, "same", 50).await;
        if !hidden.is_empty() {
            let undo = event(list.space, 60, SpaceVerbId::Undo, one([5; 32]), None);
            result(&invoke(&mut list.owner, undo).await);
        }
        let page = list.opens(2, None).await;
        let page = page.expect("the page of the second person");
        assert_eq!(page.stored, 1, "{page:?}");
        positions.push(page.position());
        list.server.stop().await;
    }
    assert_eq!(positions[0], positions[1]);
}
