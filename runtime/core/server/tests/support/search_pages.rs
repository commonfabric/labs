//! Pages that show the hits of a search in a list that is not in memory.

use super::*;

/// Every tenth note has the word that everybody searches first.
const NOTES: &str = r#"
import {pattern,handler,searchText,UI,type PatternState,type Default,type PerUser,type Principal} from '@commonfabric/pattern-language';
type State = {owner:Principal; notes:Default<{title:string}[],[]>; word:PerUser<Default<string,"word1">>; ticks:Default<number,0>};
const fill = handler<{},State>((_,s)=>{
  for (let n=0;n<400;n++) s.notes.push({title:`note${n} word${n%40}`});
});
const add = handler<{},State>((_,s)=>{s.notes.push({title:"added word1"});});
const tick = handler<{},State>((_,s)=>{s.ticks=s.ticks+1;});
const other = handler<{},State>((_,s)=>{s.word="word2";});
export const Page = pattern((s:PatternState<State>)=>({
  fill:fill(s), add:add(s), tick:tick(s), other:other(s),
  [UI]:<main><b>{s.ticks}</b>{searchText(s.notes,s.word,{fields:n=>[n.title]}).slice(0,20)
    .map(hit=><p>{hit.row.title}</p>)}</main>
}));
"#;

/// The numbers of the notes in a message to a page. Texts are in UTF-16.
fn notes(bytes: &[u8]) -> Vec<u32> {
    let units: String = bytes
        .iter()
        .map(|&b| if b == 0 { '\u{0}' } else { char::from(b) })
        .filter(|&c| c != '\u{0}')
        .collect();
    let mut found: Vec<u32> = units
        .split("note")
        .skip(1)
        .filter_map(|text| text.split(' ').next()?.parse().ok())
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The page needs the rows of its hits and no others. So an opening, and a press
/// that has nothing to do with the search, read a few rows of a list with 400.
#[tokio::test]
async fn a_page_with_a_search_reads_the_rows_of_its_hits() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("work.jsonl");
    fs::write(&log, "").unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install_source(&mut owner, target, NOTES).await;
    let press = async |owner: &mut Socket, n, verb: &str| {
        let sent = invoke(owner, app.call(n, verb)).await;
        assert_eq!(result(&sent), &Value::Unit, "{verb}");
    };
    press(&mut owner, 20, "fill").await;
    // A server that starts has none of the rows in memory.
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    fs::write(&log, "").unwrap();

    let browser = socket::authenticate_url(format!("ws://{}/ws", server.1), 1).await;
    let (space, instance) = (app.app.0.to_vec(), app.app.1.to_vec());
    let view = app.export("[UI]");
    let (mut page, first) = socket::subscription(browser, space, instance, false, view).await;
    let hits = |word| (0..400).filter(|n| n % 40 == word).collect::<Vec<u32>>();
    assert_eq!(notes(&first.rows), hits(1));
    press(&mut owner, 21, "tick").await;
    receive(&mut page).await;
    press(&mut owner, 22, "other").await;
    assert_eq!(notes(&receive(&mut page).await), hits(2));
    press(&mut owner, 23, "add").await;
    // The answer to a repeat follows the lines of the presses before it.
    press(&mut owner, 23, "add").await;

    let lines = fs::read_to_string(&log).unwrap();
    let rows: Vec<_> = lines
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .map(|line| {
            let count = |of: &serde_json::Value| of["rows_decoded"].as_u64().unwrap();
            count(&line) + count(&line["writer"])
        })
        .collect();
    assert!(rows.len() >= 4, "{lines}");
    // The check of every narrowed read compares it with the whole list.
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        assert!(rows.iter().all(|&rows| rows < 60), "{lines}");
    }
}
