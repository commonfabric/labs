//! Values that refer to a row of a long list which is not in memory.

use super::*;

const LIST: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerUser,type Principal} from '@commonfabric/pattern-language';
interface Item {title:string; at:number}
interface Note {text:string; about:Item}
interface State {owner:Principal; items:Default<Item[],[]>; notes:Default<Note[],[]>;
  ticks:Default<number,0>; said:Default<string,"">;
  selected:PerUser<Item|undefined>; note:PerUser<Note|undefined>}
const fill = handler<{},State>((_,s)=>{
  for (let n=0;n<400;n++) s.items.push({title:`item${n}`,at:n});
});
const choose = handler<{},State>((_,s)=>{ s.selected=s.items.find(i=>i.at===7); });
const last = handler<{},State>((_,s)=>{ s.selected=s.items.find(i=>i.at===399); });
const fresh = handler<{},State>((_,s)=>{
  s.items.push({title:"fresh",at:5000});
  s.selected=s.items.find(i=>i.at===5000);
});
const write = handler<{},State>((_,s)=>{
  const item=s.items.find(i=>i.at===9);
  if (item!==undefined) s.notes.push({text:"about nine",about:item});
});
const open = handler<{},State>((_,s)=>{ s.note=s.notes.find(n=>n.text==="about nine"); });
const tick = handler<{},State>((_,s)=>{ s.ticks=s.ticks+1; });
const tell = handler<{},State>((_,s)=>{
  s.said=s.selected===undefined ? "nothing" : `said ${s.selected.title}`;
});
const follow = handler<{},State>((_,s)=>{
  s.said=s.note===undefined ? "nothing" : `said ${s.note.about.title}`;
});
const mark = handler<{},State>((_,s)=>{ if (s.selected!==undefined) s.selected.title="marked"; });
const drop = handler<{},State>((_,s)=>{
  const item=s.items.find(i=>i.at===7);
  if (item!==undefined) s.items.remove(item);
});
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s), choose:choose(s), last:last(s), fresh:fresh(s), write:write(s), open:open(s),
  tick:tick(s), tell:tell(s), follow:follow(s), mark:mark(s), drop:drop(s),
  said:s.said, titles:s.items.map(i=>i.title),
  [UI]:<main><b>{s.ticks}</b>
    {s.items.toSorted((a,b)=>b.at-a.at).slice(0,3).map(i=><p>{i.title}</p>)}</main>
}));
"#;

/// A person who has chosen a row loads that row, and not its list: when the page
/// opens, when a press reads or changes the chosen row, and when it does neither.
#[tokio::test]
async fn a_reference_to_a_row_loads_that_row_and_not_its_list() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("work.jsonl");
    fs::write(&log, "").unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install_source(&mut owner, target, LIST).await;
    let mut n = 19;
    let mut press = async |owner: &mut Socket, verb: &str| {
        n += 1;
        let sent = invoke(owner, app.call(n, verb)).await;
        println!("OUTCOME {verb} {:?}", sent.outcomes);
    };
    press(&mut owner, "fill").await;
    press(&mut owner, "choose").await;
    press(&mut owner, "write").await;
    press(&mut owner, "open").await;
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    fs::write(&log, "").unwrap();
    let mut seen = 0;
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.1), 1).await;
    let (space, instance) = (app.app.0.to_vec(), app.app.1.to_vec());
    let (mut page, _) =
        socket::subscription(browser, space, instance, false, app.export("[UI]")).await;
    for verb in [
        "tick", "tell", "follow", "mark", "tell", "last", "tell", "fresh", "tell", "choose",
        "drop", "tell", "tick",
    ] {
        press(&mut owner, verb).await;
        let wait = std::time::Duration::from_millis(700);
        let _ = tokio::time::timeout(wait, receive(&mut page)).await;
        let said = rows(&mut owner, app.app, app.export("said"), None).await;
        let text = fs::read_to_string(&log).unwrap();
        for line in text.lines().skip(seen) {
            seen += 1;
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            println!(
                "ROWS {verb} {} {} {}",
                line["request"], line["rows_decoded"], line["writer"]["rows_decoded"]
            );
        }
        println!("SAID {verb} {said:?}");
    }
}
