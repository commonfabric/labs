//! Values that refer to a row of a long list which is not in memory.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{instance, pattern},
    refused_plans::{Desk, PAGE},
    undone_rows::{gets, joined, press},
    *,
};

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
export const List = pattern((s:PatternState<State>)=>({
  fill:fill(s), choose:choose(s), last:last(s), fresh:fresh(s), write:write(s), open:open(s),
  tick:tick(s), tell:tell(s), follow:follow(s), mark:mark(s),
  said:s.said, titles:s.items.map(i=>i.title),
  [UI]:<main><b>{s.ticks}</b><i>{s.selected?.title}</i>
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
        assert_eq!(result(&sent), &Value::Unit, "{verb}");
    };
    for verb in ["fill", "choose", "write", "open"] {
        press(&mut owner, verb).await;
    }
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    fs::write(&log, "").unwrap();
    let mut seen = 0;
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.1), 1).await;
    let (space, instance) = (app.app.0.to_vec(), app.app.1.to_vec());
    let (mut page, first) =
        socket::subscription(browser, space, instance, false, app.export("[UI]")).await;
    assert!(holds(&first.rows, "item7"));
    assert!(holds(&first.rows, "item399"));
    assert!(!holds(&first.rows, "item9"));
    for (verb, text) in [
        ("tick", ""),
        ("tell", "said item7"),
        ("follow", "said item9"),
        ("mark", "said item9"),
        ("tell", "said marked"),
        ("last", "said marked"),
        ("tell", "said item399"),
        // The event that writes the row also refers to it.
        ("fresh", "said item399"),
        ("tell", "said fresh"),
        ("choose", "said fresh"),
        ("tell", "said marked"),
        ("tick", "said marked"),
    ] {
        press(&mut owner, verb).await;
        let selected = match verb {
            "choose" | "mark" => Some("marked"),
            "last" => Some("item399"),
            "fresh" => Some("fresh"),
            _ => None,
        };
        if selected.is_some() || verb == "tick" {
            let ServerMessage::Frame(frame) = socket::receive(&mut page).await else {
                panic!("Expected a page update after {verb}");
            };
            if let Some(title) = selected {
                assert!(
                    frame.deltas.iter().any(|d| holds(&d.delta, title)),
                    "{verb}"
                );
            }
        }
        let said = rows(&mut owner, app.app, app.export("said"), None).await;
        assert!(text.is_empty() || holds(&said, text), "{verb}: {text}");
        let log = fs::read_to_string(&log).unwrap();
        for line in log.lines().skip(seen) {
            seen += 1;
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            let decoded = [&line["rows_decoded"], &line["writer"]["rows_decoded"]];
            // The check of a narrowed read also loads the list.
            if std::env::var_os("CF_CHECK_LOADS").is_none() {
                let decoded: u64 = decoded.iter().map(|n| n.as_u64().unwrap()).sum();
                assert!(decoded < 20, "{verb}: {line}");
            }
        }
    }
    assert!(seen > 0);
}

/// The control belongs to a different item from the selection. Its argument
/// names neither row, but the server still checks who may name the owner.
#[tokio::test]
async fn a_control_can_belong_to_an_unselected_row() {
    let source = r#"
import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Item {at:number; title:string}
interface State {items:Default<Item[],[]>; selected?:Item; said:Default<string,"">}
const add = handler<void,State>((_,s)=>{
    s.items.push({at:1,title:"first"});
    s.items.push({at:2,title:"last"});
    s.selected=s.items.find(i=>i.at===1);
});
const tell = handler<void,State>((_,s)=>{ s.said=s.selected?.title ?? "none"; });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, said:s.said,
    [UI]:<main>{s.items.map(i=><button onClick={tell(s)}>{i.title}</button>)}</main>
}));
"#;
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(source).await;
    let n = desk.next();
    let add = unit_event(&mut desk.owner, app.address, "add", n).await;
    let filled = invoke(&mut desk.owner, add).await;
    let Outcome::Receipt(receipt) = &filled.replies[0].kind else {
        panic!("The handler returned no receipt");
    };
    let Disposition::Committed { minted, .. } = &receipt.disposition else {
        panic!("The handler wrote no items");
    };
    let browser = socket::authenticate_url(format!("ws://{}/ws", desk.server.addr), 1).await;
    let (mut page, _) = socket::subscription(
        browser,
        app.address.0.to_vec(),
        app.address.1.to_vec(),
        false,
        app.page,
    )
    .await;
    let mut tell = event(
        app.address,
        desk.next(),
        SpaceVerbId::Leave,
        vec![0; 4],
        None,
    );
    tell.handler = app.lock.handlers.active["entry#tell"];
    tell.plan = Some(app.plan.0);
    tell.owning_row = Some(minted[1].id.to_vec());
    let reply = invoke(&mut page, tell.clone()).await;
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
    assert!(gets(&mut desk, app.address, "said", None, "first").await);
    tell.client_event_id = vec![desk.next(); 32];
    tell.owning_row = Some(vec![9; 32]);
    let reply = invoke(&mut page, tell).await;
    assert!(
        matches!(&reply.outcomes[0].kind, Outcome::Refused { reason } | Outcome::Rejected { reason }
        if reason.class() == ReasonClass::NotFound),
        "{reply:?}"
    );
    desk.server.stop().await;
}

/// CLIENT-18. A wrong form is an error of the client, whatever row the event names.
#[tokio::test]
async fn a_malformed_event_is_invalid_if_it_names_a_row_that_was_not_sent() {
    let source = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {said:Default<string,"nothing">}
const add = handler<void,State>((_,s)=>{ s.said="added"; });
export const Counter = pattern((s:PatternState<State>)=>({add:add(s),said:s.said}));
"#;
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, source, n).await;
    let n = desk.next();
    let counter = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
    let n = desk.next();
    let mut add = unit_event(&mut desk.owner, counter, "add", n).await;
    add.owning_row = Some(vec![9; 32]);
    let mut short = add.clone();
    short.client_event_id = vec![1; 8];
    let mut unstated = add.clone();
    unstated.statement = vec![1];
    for (event, expected) in [
        (add, ReasonClass::NotFound),
        (short, ReasonClass::Invalid),
        (unstated, ReasonClass::Invalid),
    ] {
        let reply = invoke(&mut desk.owner, event).await;
        let Outcome::Rejected { reason } = &reply.replies[0].kind else {
            panic!("{reply:?}")
        };
        assert_eq!(reason.class(), expected, "{reply:?}");
    }
    assert!(gets(&mut desk, counter, "said", None, "nothing").await);
    desk.server.stop().await;
}

const RESERVED: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Confidential,type Verb,type JSX} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"READER"}];
interface Item {title:string; at:number}
interface State {items:Default<Item[],[]>; chosen:Confidential<Default<Item|null,null>,Reader>;
  told:Confidential<Default<string,"nothing">,Reader>}
type Output = {add:Verb<void>; choose:Verb<void>; clear:Verb<void>; tell:Verb<void>; count:number;
  told:Confidential<string,Reader>; [UI]:JSX.Element};
const add = handler<void,State>((_,s)=>{
  for (let n=0;n<400;n++) s.items.push({title:`item${n}`,at:n});
});
const choose = handler<void,State>((_,s)=>{
  const item=s.items.find(i=>i.at===7);
  if (item!==undefined) s.chosen=item;
});
const clear = handler<void,State>((_,s)=>{ s.chosen=null; });
const tell = handler<void,State>((_,s)=>{
  s.told=s.chosen===null ? "no row" : `row ${s.chosen.title}`;
});
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
  add:add(s), choose:choose(s), clear:clear(s), tell:tell(s), count:s.items.length, told:s.told,
  [UI]:<p>{s.told}</p>
}));
"#;

/// The row that a private field refers to is as private as the field, and so is
/// the answer that it refers to none.
#[tokio::test]
async fn a_private_reference_tells_nobody_else_whether_there_is_a_row() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk
        .install(&RESERVED.replace("READER", &did(&id(1))))
        .await;
    press(&mut desk, app.address, "add").await;
    joined(&mut desk).await;
    for (verb, told) in [
        ("choose", "row item7"),
        ("clear", "no row"),
        ("choose", "row item7"),
    ] {
        desk = desk.restart().await;
        press(&mut desk, app.address, verb).await;
        press(&mut desk, app.address, "tell").await;
        assert!(gets(&mut desk, app.address, "told", None, told).await);
        // Another owner of the space gets neither answer.
        desk.owner = desk.server.connect(2).await;
        assert!(!gets(&mut desk, app.address, "told", None, "row").await);
    }
    desk.server.stop().await;
}

const OWN: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
interface Item {title:string; at:number}
interface State {items:Default<Item[],[]>; selected:PerUser<Item|undefined>; said:PerUser<Default<string,"">>}
const add = handler<void,State>((_,s)=>{
  for (let n=0;n<400;n++) s.items.push({title:`item${n}`,at:n});
});
const first = handler<void,State>((_,s)=>{ s.selected=s.items.find(i=>i.at===7); });
const last = handler<void,State>((_,s)=>{ s.selected=s.items.find(i=>i.at===399); });
const tell = handler<void,State>((_,s)=>{
  s.said=s.selected===undefined ? "no row" : `row ${s.selected.title}`;
});
export const Page = pattern((s:PatternState<State>)=>({
  add:add(s), first:first(s), last:last(s), tell:tell(s), count:s.items.length, said:s.said,
  [UI]:<p>{s.said}</p>
}));
"#;

/// Each person has a chosen row of their own.
#[tokio::test]
async fn two_people_refer_to_different_rows_of_one_list() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(OWN).await;
    press(&mut desk, app.address, "add").await;
    press(&mut desk, app.address, "first").await;
    desk = desk.restart().await;
    joined(&mut desk).await;
    let mut other = desk.server.connect(1).await;
    for (verb, theirs) in [(None, "no row"), (Some("last"), "row item399")] {
        if let Some(verb) = verb {
            press(&mut desk, app.address, verb).await;
        }
        press(&mut desk, app.address, "tell").await;
        assert!(gets(&mut desk, app.address, "said", None, theirs).await);
        std::mem::swap(&mut desk.owner, &mut other);
        press(&mut desk, app.address, "tell").await;
        assert!(gets(&mut desk, app.address, "said", None, "row item7").await);
        std::mem::swap(&mut desk.owner, &mut other);
    }
    desk.server.stop().await;
}

/// A public selection can point to a row whose title has fewer readers.
/// Both people see the public field and the list beside the selection.
#[tokio::test]
async fn a_selected_row_keeps_the_label_of_its_title() {
    let source = r#"
import {pattern,handler,UI,type PatternState,type Default,type Confidential,type Verb,type JSX} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"READER"}];
interface Item {at:number; name:string; title:Confidential<string,Reader>}
interface State {items:Default<Item[],[]>; selected?:Item}
const add = handler<void,State>((_,s)=>{
    s.items.push({at:1,name:"chosen",title:"reserved"});
    s.items.push({at:2,name:"latest",title:"another"});
    s.selected=s.items.find(i=>i.at===1);
});
type Output = {add:Verb<void>; count:number; name:string; title:Confidential<string,Reader>; [UI]:JSX.Element};
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, name:s.selected?.name ?? "", title:s.selected?.title ?? "",
    [UI]:<main><p>{s.selected?.name}</p>
      {s.items.toSorted((a,b)=>b.at-a.at).slice(0,1).map(i=><b>{i.name}</b>)}
    </main>
}));
"#;
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(&source.replace("READER", &did(&id(1)))).await;
    press(&mut desk, app.address, "add").await;
    desk = desk.restart().await;
    joined(&mut desk).await;
    for person in [2, 1] {
        desk.owner = desk.server.connect(person).await;
        assert!(gets(&mut desk, app.address, "name", None, "chosen").await);
        assert_eq!(
            gets(&mut desk, app.address, "title", None, "reserved").await,
            person == 1
        );
        assert!(!gets(&mut desk, app.address, "title", None, "another").await);
        let browser =
            socket::authenticate_url(format!("ws://{}/ws", desk.server.addr), person).await;
        let (_, first) = socket::subscription(
            browser,
            app.address.0.to_vec(),
            app.address.1.to_vec(),
            false,
            app.page,
        )
        .await;
        assert!(holds(&first.rows, "chosen"));
        assert!(holds(&first.rows, "latest"));
        assert!(!holds(&first.rows, "reserved"));
    }
    desk.server.stop().await;
}
