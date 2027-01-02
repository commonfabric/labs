//! Which edits of a shared text a page and a handler read.

use super::{
    instance_bindings::{compiled, instance, pattern},
    part_lookups::{Tab, call, outcome, paints},
    *,
};
use commonfabric_core_abi::collaborative::{Action, Delivery, Editor, Request, Update};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

const PAGE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Text,type TextRange} from "@commonfabric/pattern-language";
type State = {body:Default<Text,"abcdef">; hits:Default<number,0>; mark?:TextRange};
const type = handler<{times:number},State>(({times},s)=>{
    for(let n=0;n<times;n+=1) s.body.applyChanges([{from:0,to:0,insert:"x"}]);
});
const hit = handler<{by:number},State>(({by},s)=>{s.hits+=by;});
const stamp = handler<{at:number},State>(({at},s)=>{s.mark=s.body.range(1,3,at);});
const replace = handler<{text:string},State>(({text},s)=>{s.body=text;});
export const Page = pattern((s:PatternState<State>)=>({
    type:type(s), hit:hit(s), stamp:stamp(s), replace:replace(s),
    [UI]:<main>
        <cf-code-editor $value={s.body}/>
        <p>{`${s.hits} hits at version ${s.body.version}`}</p>
        <p>{s.mark===undefined ? "unmarked" : `marked ${s.mark.from} to ${s.mark.to}`}</p>
    </main>
}));
export default Page;
"#;

struct Note {
    dir: tempfile::TempDir,
    server: Binary,
    owner: Socket,
    app: Space,
    page: PlanLock,
    events: u8,
}

impl Note {
    async fn open() -> Self {
        Self::with_page(PAGE).await
    }

    async fn with_page(source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("work.jsonl"), "").unwrap();
        let server = Binary::launch(dir.path(), serde_json::json!({}));
        let mut owner = server.socket(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, 2, grant).await;
        let page = pattern(&mut owner, space, source, 3).await;
        let app = instance(&mut owner, space, &page, 4, &[]).await;
        Self {
            dir,
            server,
            owner,
            app,
            page,
            events: 20,
        }
    }

    async fn tab(&self, person: u8) -> (Tab, Vec<u8>) {
        let url = format!("ws://{}/ws", self.server.1);
        let socket = socket::authenticate_url(url, person).await;
        Tab::show(socket, "note", self.app, &self.page).await
    }

    async fn number(&mut self, verb: &str, name: &str, value: f64) {
        self.events += 1;
        let arguments = vec![(name, Argument::Number(Number::new(value)))];
        call(&mut self.owner, self.app, verb, self.events, arguments).await;
    }

    /// An unavailable version faults the handler before it writes the mark.
    async fn stamp_faults(&mut self, version: f64) {
        self.events += 1;
        let at = vec![("at", Argument::Number(Number::new(version)))];
        assert_eq!(
            outcome(&mut self.owner, self.app, "stamp", self.events, at).await,
            Outcome::Fault
        );
    }

    /// The rows read for all requests since the last call, for the open pages
    /// and for the writer.
    async fn rows_read(&mut self) -> u64 {
        // The line of an event can follow its answer. Another request of the
        // space takes a later turn.
        self.tab(2).await;
        let path = self.dir.path().join("work.jsonl");
        let lines = fs::read_to_string(&path).unwrap();
        fs::write(&path, "").unwrap();
        lines
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|line| line["request"] == "event")
            .map(|line| {
                line["rows_read"].as_u64().unwrap() + line["writer"]["rows_read"].as_u64().unwrap()
            })
            .sum()
    }
}

/// The browser of a person who clicks in a text sends the version that it shows.
/// Others can have edited the text since.
#[tokio::test]
async fn a_position_of_an_earlier_version_moves_with_the_later_edits() {
    let mut note = Note::open().await;
    let (mut tab, first) = note.tab(1).await;
    assert!(paints(&first, "0 hits at version 0") && paints(&first, "unmarked"));
    note.number("type", "times", 40.).await;
    tab.follow("typed", vec!["0 hits at version 40"]).await;
    for (version, expected) in [
        (0., "marked 41 to 43"),
        (39., "marked 2 to 4"),
        (40., "marked 1 to 3"),
        (12., "marked 29 to 31"),
    ] {
        note.number("stamp", "at", version).await;
        tab.follow(expected, vec![expected]).await;
        for person in [1, 2] {
            let (_, shown) = note.tab(person).await;
            assert!(paints(&shown, expected), "{expected} for {person}");
        }
    }
    // A later edit moves the stored position on an open page and on a new one.
    note.number("type", "times", 5.).await;
    tab.follow("moved", vec!["marked 34 to 36", "0 hits at version 45"])
        .await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "marked 34 to 36") && paints(&shown, "0 hits at version 45"));

    note.stamp_faults(46.).await;

    let text = vec![("text", Argument::Text("another text".into()))];
    call(&mut note.owner, note.app, "replace", 91, text).await;
    tab.follow("replaced", vec!["0 hits at version 46"]).await;
    note.number("stamp", "at", 46.).await;
    tab.follow("marked again", vec!["marked 1 to 3"]).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "marked 1 to 3") && paints(&shown, "0 hits at version 46"));
}

/// The browser moves the positions that it shows with each edit that arrives. A
/// view that came before the edit would have its positions moved twice.
#[tokio::test]
async fn an_open_page_gets_an_edit_before_the_positions_that_it_moved() {
    let mut note = Note::open().await;
    note.number("stamp", "at", 0.).await;
    let (mut tab, shown) = note.tab(1).await;
    assert!(paints(&shown, "marked 1 to 3"));
    let plan = compiled(PAGE, &note.page);
    let (view, holes) = plan.interface.text_editors.iter().next().unwrap();
    let editor = Editor {
        sub_id: note.page.views.active["entry#Page.[UI]"],
        view: view.0,
        hole: holes.keys().next().unwrap().0,
        at: None,
    };
    let action = Action::Snapshot;
    let request = Request { editor, action }.encode().unwrap();
    tab.socket
        .send(Message::Binary(request.into()))
        .await
        .unwrap();
    let mut order = Vec::new();
    let mut typed = false;
    while order.last() != Some(&"positions") {
        let wait = std::time::Duration::from_secs(20);
        let message = timeout(wait, tab.socket.next())
            .await
            .unwrap_or_else(|_| panic!("Only {order:?}"));
        let data = message.unwrap().unwrap().into_data();
        if let Some(updates) = Delivery::decode(&data) {
            for delivery in updates {
                match &*delivery.update {
                    Update::Snapshot { .. } => order.push("text"),
                    Update::Edit { .. } => order.push("edit"),
                    _ => {}
                }
            }
        } else if matches!(ServerMessage::decode(&data), Ok(ServerMessage::Frame(_))) {
            order.push("positions");
        }
        if !typed && order == ["text"] {
            note.number("type", "times", 1.).await;
            typed = true;
        }
    }
    assert_eq!(order, ["text", "edit", "positions"]);
}

#[tokio::test]
async fn a_position_lasts_only_as_long_as_its_holder() {
    let mut note = Note::with_page(r#"
import {pattern,handler,UI,anchorsOf,type FieldAnchors,type PatternState,type Default,type Text,type TextRange} from "@commonfabric/pattern-language";
interface Topic {title:string}
type State = {body:Default<Text,"abcdef">; topics:Default<Topic[],[]>; notes:Default<{mark:TextRange;topic:Topic}[],[]>; other:Default<{index:number;body:Default<Text,"unrelated">}[],[]>};
const fill = handler<{times:number},Pick<State,"other">>(({times},s)=>{
    for(let n=0;n<times;n+=1) s.other.push({index:n});
});
const stamp = handler<{keep:number},State>(({keep},s)=>{
    s.topics.push({title:"test"});
    const topic = s.topics.at(-1);
    if(topic===undefined) throw new Error("Missing topic");
    s.notes.push({mark:s.body.range(1,3),topic});
    if(keep===0) for(const item of s.notes.slice()) s.notes.remove(item);
});
const count = handler<{expected:number},Pick<State,"body">>(({expected},s)=>{
    const anchors:FieldAnchors=anchorsOf(s.body);
    if(anchors.size!==expected) throw new Error("Unexpected anchor count");
});
const type = handler<{at:number},State>(({at},s)=>{
    s.body.applyChanges([{from:at,to:at,insert:"x"}]);
});
export const Page = pattern((s:PatternState<State>)=>({
    stamp:stamp(s), type:type(s), count:count(s), fill:fill(s),
    [UI]:<main><cf-code-editor $value={s.body}/>
      <p>{`${s.notes.length} marks`}</p>
      {s.notes.map(n=><p>{`from ${n.mark.from} to ${n.mark.to}`}</p>)}
    </main>
}));
export default Page;
"#).await;
    note.number("stamp", "keep", 0.).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "0 marks"));
    note.number("count", "expected", 0.).await;
    note.number("stamp", "keep", 1.).await;
    // Counting the positions needs the holder but none of the other texts.
    let mut counts = Vec::new();
    for times in [1., 100.] {
        note.number("fill", "times", times).await;
        note.number("count", "expected", 2.).await;
        note.rows_read().await;
        note.number("count", "expected", 2.).await;
        counts.push(note.rows_read().await);
    }
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        assert!(counts[0] > 0);
        assert_eq!(counts[0], counts[1]);
    }
    note.number("type", "at", 0.).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "1 marks") && paints(&shown, "from 2 to 4"));
}

/// A trimmed history keeps the edits from its oldest kept version on.
#[tokio::test]
async fn a_position_from_before_the_kept_edits_faults_the_handler() {
    use commonfabric_core_store::{binding::Store, log::trim_batch_log};
    let mut note = Note::open().await;
    note.number("type", "times", 40.).await;
    note.number("type", "times", 5.).await;
    // Stop the server, so that the test can trim the history in its file.
    let data = note.dir.path().join("spaces/data");
    let file = sharded_path(&data, note.app.0).join("space.sqlite");
    note.server = {
        drop(note.server);
        let mut store = Store::open(file).unwrap();
        let head = store.read(|s| s.image_positions()).unwrap().batch;
        // Each call drops one batch.
        while trim_batch_log(&mut store, head).unwrap() < head {}
        store.park().unwrap();
        Binary::launch(note.dir.path(), serde_json::json!({}))
    };
    note.owner = note.server.socket(1).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "0 hits at version 45"));
    note.stamp_faults(46.).await;
    note.stamp_faults(39.).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "unmarked"));
    note.number("stamp", "at", 40.).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "marked 6 to 8"));
}

#[tokio::test]
async fn an_event_reads_none_of_the_earlier_edits_of_a_text() {
    let mut note = Note::open().await;
    let (mut tab, _) = note.tab(1).await;
    let mut counts = Vec::new();
    let mut version = 0;
    for (round, edits) in [10, 100, 100].into_iter().enumerate() {
        note.number("type", "times", f64::from(edits)).await;
        version += edits;
        tab.follow(
            "typed",
            vec![&format!("{} hits at version {version}", 2 * round)],
        )
        .await;
        // The first event after an edit can also prepare something to keep.
        for hits in 1..=2 {
            note.rows_read().await;
            note.number("hit", "by", 1.).await;
            let shown = format!("{} hits at version {version}", 2 * round + hits);
            tab.follow("hit", vec![&shown]).await;
        }
        counts.push(note.rows_read().await);
    }
    eprintln!("Rows read for an event after 10, 110 and 210 edits: {counts:?}");
    // The comparison with a full evaluation reads all edits.
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        assert!(counts[0] > 0);
        assert_eq!(counts, [counts[0]; 3]);
    }
}

/// A new subscription needs the current version. Neither opening it nor
/// pressing a button on it needs the preceding edits.
#[tokio::test]
async fn opening_a_page_reads_none_of_the_earlier_edits_of_a_text() {
    let mut counts = Vec::new();
    for edits in [10, 100, 1000] {
        let mut note = Note::open().await;
        for start in (0..edits).step_by(100) {
            note.number("type", "times", f64::from((edits - start).min(100)))
                .await;
        }
        let (mut tab, shown) = note.tab(1).await;
        assert!(paints(&shown, &format!("0 hits at version {edits}")));
        // The first press can prepare the page for reuse.
        for hits in 1..=2 {
            note.number("hit", "by", 1.).await;
            tab.follow("hit", vec![&format!("{hits} hits at version {edits}")])
                .await;
        }
        note.tab(2).await;
        let lines = fs::read_to_string(note.dir.path().join("work.jsonl")).unwrap();
        let mut open = None;
        let mut press = None;
        for line in lines.lines() {
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            let rows = || {
                line["rows_read"].as_u64().unwrap() + line["writer"]["rows_read"].as_u64().unwrap()
            };
            match line["request"].as_str() {
                Some("subscribe") if open.is_none() => open = Some(rows()),
                Some("event") if open.is_some() => press = Some(rows()),
                _ => {}
            }
        }
        let (open, press) = (open.unwrap(), press.unwrap());
        eprintln!("After {edits} edits the page read {open} rows on open and {press} on press");
        counts.push(open);
    }
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        assert!(counts[0] > 0);
        assert_eq!(counts, [counts[0]; 3]);
    }
}
