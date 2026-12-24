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
type State = { items: Default<{ title: string; NOTE }[], []> };
const add = handler<{ note: string }, State>(({ note }, s) => { s.items.push(ITEM); });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <ul>{s.items.map((item) => <li>{item.title}!</li>)}{s.items.map((item) => <li>{item.title}</li>)}</ul>,
}));
"#;

/// A space of the first person in which the second one also reads. Its list has one
/// item, with this private `note`.
struct List {
    server: Server,
    owner: Socket,
    page: Space,
    space: Space,
    lock: commonfabric_core_compiler::PlanLock,
    _dir: tempfile::TempDir,
}

fn source(field: &str, item: &str) -> String {
    LIST.replace("NOTE", field)
        .replace("ITEM", item)
        .replace("OWNER", &did(&id(1)))
}

impl List {
    async fn start(field: &str, item: &str, note: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let source = source(field, item);
        let modules = [("main.tsx", &*source)];
        let (frame, lock, space) = install_instance(
            &server,
            11,
            "main.tsx",
            &modules,
            |_| Default::default(),
            false,
        )
        .await;
        let Value::Bytes(instance) = result(&frame) else {
            panic!("{frame:?}")
        };
        let page = (space.0, instance.as_slice().try_into().unwrap());
        let mut owner = server.connect(1).await;
        let promote = SpaceVerb::Grant(person(2), Role::Owner);
        commit(&mut owner, space, 19, promote).await;
        let describe = Describe {
            space: page.0,
            instance: page.1,
            request_id: 1,
        };
        let shape = exchange(&mut owner, describe.encode().unwrap()).await;
        let shape = Described::decode(&shape).unwrap();
        let verb = shape.exports.iter().find(|e| e.name == "add").unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!("{verb:?}")
        };
        let note = [(fields[0].id, Value::text(&note.into()))];
        let mut add = unit_event(&mut owner, page, "add", 5).await;
        add.arguments = arguments(&note.into()).unwrap();
        assert_eq!(result(&invoke(&mut owner, add).await), &Value::Unit);
        Self {
            server,
            owner,
            page,
            space,
            lock,
            _dir: dir,
        }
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

    /// The rows and the values that the browser of a person gets with the page.
    async fn opens(&self, reader: u8, branch: Option<u64>) -> (Vec<u8>, Vec<u8>) {
        let view = self.lock.views.active["entry#Page.[UI]"];
        let request = subscription(self.page.0, self.page.1, view);
        let request = ClientMessage::decode(&request).unwrap();
        let url = format!("ws://{}/ws", self.server.addr);
        let mut browser = socket::authenticate_url(url, reader).await;
        let bytes = exchange(&mut browser, request.encode_scoped(branch).unwrap()).await;
        let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
            panic!(
                "person {reader}, branch {branch:?}: {:?}",
                ServerMessage::decode(&bytes)
            )
        };
        assert!(first.support_rows.iter().all(|byte| *byte == 0));
        (first.rows, first.dictionaries.labels)
    }
}

#[tokio::test]
async fn a_private_field_does_not_decide_which_rows_another_person_gets() {
    let mut answers = Vec::new();
    // The first note equals the title that the page shows.
    for note in ["same", "else"] {
        let field = "note: Private<string>";
        let mut list = List::start(field, r#"{ title: "same", note }"#, note).await;
        let branch = list.fork().await;
        let mut pages = Vec::new();
        for branch in [None, Some(branch)] {
            let (own, _) = list.opens(1, branch).await;
            assert!(contains_value(&own, Value::text(&"same".into())));
            let other = list.opens(2, branch).await;
            assert!(contains_value(&other.0, Value::text(&"same".into())));
            assert!(!contains_value(&other.0, Value::text(&"else".into())));
            pages.push(other);
        }
        answers.push(pages);
        list.server.stop().await;
    }
    assert_eq!(answers[0], answers[1]);
}

/// The default of the new field is the empty text that the page shows for the
/// title.
#[tokio::test]
async fn a_save_that_adds_a_private_field_leaves_the_page_open() {
    let mut list = List::start("", r#"{ title: "" }"#, "").await;
    let source = source(
        r#"note: Private<Default<string, "">>"#,
        r#"{ title: "", note }"#,
    );
    let message = SourceMessage::SavePattern {
        request_id: 4,
        space: list.space.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(list.lock.to_json().unwrap().into_bytes()),
        },
    };
    let options = options(30, Condition::ExpectedRevision(1));
    let (saved, _) = save_message(&mut list.owner, message, options).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let branch = list.fork().await;
    for reader in [1, 2] {
        for branch in [None, Some(branch)] {
            let (rows, _) = list.opens(reader, branch).await;
            assert!(
                contains_value(&rows, Value::text(&"!".into())),
                "person {reader}"
            );
        }
    }
    list.server.stop().await;
}
