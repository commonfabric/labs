//! Which edits of a shared text a page and a handler read.

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::{Tab, call, paints, send},
    *,
};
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
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("work.jsonl"), "").unwrap();
        let server = Binary::launch(dir.path(), serde_json::json!({}));
        let mut owner = server.socket(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, 2, grant).await;
        let page = pattern(&mut owner, space, PAGE, 3).await;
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

    /// The class of the refusal of a mark at a position of `version`.
    async fn stamp_refused(&mut self, version: f64) -> Option<ReasonClass> {
        self.events += 1;
        let at = vec![("at", Argument::Number(Number::new(version)))];
        send(&mut self.owner, self.app, "stamp", self.events, at).await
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

    let refused = note.stamp_refused(46.).await;
    assert!(refused.is_some(), "A version that does not exist yet");

    let text = vec![("text", Argument::Text("another text".into()))];
    call(&mut note.owner, note.app, "replace", 91, text).await;
    tab.follow("replaced", vec!["0 hits at version 46"]).await;
    note.number("stamp", "at", 46.).await;
    tab.follow("marked again", vec!["marked 1 to 3"]).await;
    let (_, shown) = note.tab(2).await;
    assert!(paints(&shown, "marked 1 to 3") && paints(&shown, "0 hits at version 46"));
}

/// A trimmed history keeps the edits from its oldest kept version on.
#[tokio::test]
async fn a_position_from_before_the_kept_edits_is_refused() {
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
    let future = note.stamp_refused(46.).await;
    assert!(future.is_some());
    assert_eq!(note.stamp_refused(39.).await, future);
    assert_eq!(note.stamp_refused(40.).await, None);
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
        assert_eq!(counts, [counts[0]; 3]);
    }
}
