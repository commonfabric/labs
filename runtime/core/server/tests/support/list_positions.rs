//! The positions of rows that are added to a list which also changes.

use super::*;
use commonfabric_core_store::{binding::Store, schema::Value as Stored};

const LIST: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
type Item = {title:string; marks:number};
type State = {owner:Principal; next:Default<number,0>; items:Default<Item[],[]>};
const add = handler<{},State>((_,s)=>{
  s.items.push({title:"item "+String(s.next),marks:0});
  s.next = s.next+1;
});
const mark = handler<{},State>((_,s)=>{
  const first = s.items.at(0);
  if (first !== undefined) first.marks = first.marks+1;
});
const drop = handler<{},State>((_,s)=>{
  const last = s.items.at(-1);
  if (last !== undefined) s.items.remove(last);
});
const turn = handler<{},State>((_,s)=>{
  const last = s.items.at(-1);
  s.items.push({title:"item "+String(s.next),marks:0});
  if (last !== undefined) s.items.remove(last);
  s.items.push({title:"item "+String(s.next+1),marks:0});
  s.next = s.next+2;
});
export const List = pattern((s:PatternState<State>)=>({
  items:s.items.map((row)=>row.title), add:add(s), mark:mark(s), drop:drop(s), turn:turn(s),
  [UI]:<main>{s.next}{s.items.map((row)=><p>{row.title}</p>)}</main>,
}));
"#;

/// The titles in a message, without the other bytes. Texts are in UTF-16.
fn titles(bytes: &[u8]) -> Vec<String> {
    let texts: String = bytes
        .iter()
        .filter(|&&b| b != 0)
        .map(|&b| char::from(b))
        .collect();
    let titles = texts.split("item ").skip(1).map(|text| {
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        format!("item {}", &text[..end])
    });
    titles.collect()
}

/// The stored positions and titles of the list's rows, in order.
fn stored(dir: &Path, space: [u8; 32]) -> Vec<(u64, String)> {
    let path = sharded_path(&dir.join("spaces/data"), space).join("space.sqlite");
    let store = Store::open(path).unwrap();
    let mut found = store
        .read(|s| {
            let mut found = vec![];
            for relation in s.relations() {
                for row in s.scan_relation(relation)? {
                    let Some(position) = row.occurrence else {
                        continue;
                    };
                    let position = u64::from_be_bytes(position.try_into().unwrap());
                    let texts = row.fields.values().filter_map(|value| match value {
                        Stored::Text(text) => titles(text).pop(),
                        _ => None,
                    });
                    found.extend(texts.map(|title| (position, title)));
                }
            }
            Ok(found)
        })
        .unwrap();
    found.sort();
    found
}

/// A row that is added comes after all others, also if the last row was removed
/// before, in the same event or while the server was stopped. An added row costs
/// the same after a change as after another added row.
#[tokio::test]
async fn an_added_row_comes_last_after_changes_removals_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("work.jsonl");
    fs::write(&log, "").unwrap();
    let mut server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install_source(&mut owner, target, LIST).await;
    let (mut n, mut next) = (20, 0);
    let mut expected: Vec<(u64, String)> = vec![];
    let mut item = || {
        next += 1;
        format!("item {}", next - 1)
    };
    let events = |log: &Path| -> Vec<u64> {
        let text = fs::read_to_string(log).unwrap();
        let lines = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
        lines
            .filter(|line| line["request"] == "event")
            .map(|line| {
                line["rows_read"].as_u64().unwrap() + line["writer"]["rows_read"].as_u64().unwrap()
            })
            .collect()
    };
    let after = |rows: &[(u64, String)]| rows.last().map_or(0, |row| row.0 + 1);
    for round in 0..4 {
        // A page that is open takes part in the commits of its space.
        let mut page = None;
        if round % 2 == 1 {
            let browser = socket::authenticate_url(format!("ws://{}/ws", server.1), 1).await;
            let (space, instance) = (app.app.0.to_vec(), app.app.1.to_vec());
            let view = app.export("[UI]");
            page = Some(socket::subscription(browser, space, instance, false, view).await);
        }
        // The server can write the line of an event after its answer, but
        // before it answers the next request to the space.
        rows(&mut owner, app.app, app.export("items"), None).await;
        let before = events(&log).len();
        for verb in [
            "add", "add", "mark", "add", "add", "drop", "add", "turn", "add", "drop", "drop",
            "turn", "drop", "add",
        ] {
            n += 1;
            let sent = invoke(&mut owner, app.call(n, verb)).await;
            assert_eq!(result(&sent), &Value::Unit, "{verb}");
            match verb {
                "add" => expected.push((after(&expected), item())),
                "drop" => drop(expected.pop()),
                "turn" => {
                    let last = expected.len().checked_sub(1);
                    expected.push((after(&expected), item()));
                    expected.push((after(&expected), item()));
                    last.map(|last| expected.remove(last));
                }
                _ => {}
            }
        }
        rows(&mut owner, app.app, app.export("items"), None).await;
        let [_, _, _, changed, again, ..] = events(&log)[before..] else {
            panic!("missing lines")
        };
        // The check of every narrowed read also loads the list, which grows.
        if std::env::var_os("CF_CHECK_LOADS").is_none() {
            assert_eq!(changed, again, "round {round}");
        }

        // Two sessions add at the same time.
        let mut other = server.socket(1).await;
        n += 2;
        let (one, two) = tokio::join!(
            invoke(&mut owner, app.call(n - 1, "add")),
            invoke(&mut other, app.call(n, "add")),
        );
        assert_eq!((result(&one), result(&two)), (&Value::Unit, &Value::Unit));
        for _ in 0..2 {
            expected.push((after(&expected), item()));
        }
        drop(page);

        // A read gives the first 20 rows.
        let shown_first: Vec<_> = expected.iter().take(20).map(|row| row.1.clone()).collect();
        let shown = rows(&mut owner, app.app, app.export("items"), None).await;
        assert_eq!(titles(&shown), shown_first);
        drop(server);
        let stored = stored(dir.path(), target.0);
        assert_eq!(stored, expected);
        server = Binary::launch(dir.path(), serde_json::json!({}));
        owner = server.socket(1).await;
        let shown = rows(&mut owner, app.app, app.export("items"), None).await;
        assert_eq!(titles(&shown), shown_first);
    }
}

/// The next event finds the end of the list again if a commit was undone.
#[tokio::test]
async fn an_added_row_comes_last_after_a_commit_that_was_undone() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install_source(&mut owner, target, LIST).await;
    let mut n = 20;
    let mut press = async |owner: &mut Socket, verb: &str| {
        n += 1;
        let sent = invoke(owner, app.call(n, verb)).await;
        *result(&sent) == Value::Unit
    };
    for _ in 0..4 {
        assert!(press(&mut owner, "add").await);
    }
    drop(server);
    // A fifth row makes the commit too large (STORE-83).
    let path = sharded_path(&dir.path().join("spaces/data"), target.0).join("space.sqlite");
    let database = rusqlite::Connection::open(path).unwrap();
    let tables: Vec<String> = database
        .prepare(
            "SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c
             WHERE m.type = 'table' AND c.name = 'occurrence'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let rows = |table: &String| {
        let count = format!("SELECT count(occurrence) FROM \"{table}\"");
        database.query_row(&count, [], |row| row.get::<_, u32>(0))
    };
    let mut lists = tables.iter().filter(|table| rows(table).unwrap() == 4);
    let (Some(table), None) = (lists.next(), lists.next()) else {
        panic!("{tables:?}")
    };
    let size = i64::from(commonfabric_core_store::binding::COMMIT_PAGES) * 4096;
    database
        .execute_batch(&format!(
            "CREATE TABLE padding(data BLOB);
             CREATE TRIGGER large AFTER INSERT ON \"{table}\"
             WHEN (SELECT count(*) FROM \"{table}\") = 5 BEGIN
                 INSERT INTO padding VALUES(zeroblob({size}));
             END;"
        ))
        .unwrap();
    drop(database);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    assert!(press(&mut owner, "drop").await);
    assert!(press(&mut owner, "add").await);
    assert!(!press(&mut owner, "add").await, "The commit is not undone");
    for verb in ["mark", "drop", "add"] {
        assert!(press(&mut owner, verb).await, "{verb}");
    }
    drop(server);
    let positions = stored(dir.path(), target.0);
    let positions: Vec<_> = positions.into_iter().map(|row| row.0).collect();
    assert_eq!(positions, [0, 1, 2, 3]);
}
