//! The positions of rows that are added to a list which also changes.

use super::*;
use commonfabric_core_store::binding::Store;

const LIST: &str = r#"
import {pattern,handler,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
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
}));
"#;

/// The titles of the list's rows, in the order in which a reader gets them.
async fn titles(s: &mut Socket, app: &Inbox) -> Vec<String> {
    let bytes = rows(s, app.app, app.export("items"), None).await;
    // Texts are in UTF-16.
    let texts: String = bytes
        .into_iter()
        .filter(|&b| b != 0)
        .map(char::from)
        .collect();
    let numbers = texts.split("item ").skip(1).map(|text| {
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        format!("item {}", &text[..end])
    });
    numbers.collect()
}

/// The positions of the list's rows, in order.
fn positions(dir: &Path, space: [u8; 32]) -> Vec<u64> {
    let path = sharded_path(&dir.join("spaces/data"), space).join("space.sqlite");
    let store = Store::open(path).unwrap();
    let mut found: Vec<u64> = store
        .read(|s| {
            let mut found = vec![];
            for relation in s.relations() {
                for row in s.scan_relation(relation)? {
                    let bytes = row.occurrence.as_deref();
                    found.extend(bytes.map(|b| u64::from_be_bytes(b.try_into().unwrap())));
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
    let mut expected: Vec<String> = vec![];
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
    for round in 0..3 {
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
                "add" => expected.push(item()),
                "drop" => drop(expected.pop()),
                "turn" => {
                    let last = expected.len().checked_sub(1);
                    expected.push(item());
                    last.map(|last| expected.remove(last));
                    expected.push(item());
                }
                _ => {}
            }
        }
        rows(&mut owner, app.app, app.export("items"), None).await;
        let [_, _, _, after, again, ..] = events(&log)[before..] else {
            panic!("missing lines")
        };
        assert_eq!(after, again, "round {round}");

        // Two sessions add at the same time.
        let mut other = server.socket(1).await;
        n += 2;
        let (one, two) = tokio::join!(
            invoke(&mut owner, app.call(n - 1, "add")),
            invoke(&mut other, app.call(n, "add")),
        );
        assert_eq!((result(&one), result(&two)), (&Value::Unit, &Value::Unit));
        expected.extend([item(), item()]);

        assert_eq!(titles(&mut owner, &app).await, expected);
        drop(server);
        let stored = positions(dir.path(), target.0);
        assert_eq!(stored.len(), expected.len());
        assert!(stored.is_sorted_by(|a, b| a < b), "{stored:?}");
        server = Binary::launch(dir.path(), serde_json::json!({}));
        owner = server.socket(1).await;
        assert_eq!(titles(&mut owner, &app).await, expected);
    }
}
