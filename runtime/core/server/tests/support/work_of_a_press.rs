//! Counts the work of a press at two sizes of its page.
//!
//! A press should cost the same however much else the page lists and however
//! many people have it open. A time cannot show this on a busy machine, but the
//! server's own counts are equal in every run. Each press runs at two sizes, and
//! the difference, divided by the number of added items, is its growth.
//! `work_of_a_press.json` holds the accepted growth of each press. A press whose
//! growth is not 0 also has a reason there.

use std::{collections::BTreeMap, env, process::Command, time::Duration};

use serde::{Deserialize, Serialize};

use super::{
    cross_space_verbs::refused,
    refused_plans::{App, Desk, PAGE},
    undone_rows::cards,
    *,
};

/// A page that lists cards, each an instance with rows of its own. `shown` is
/// what it shows of a card.
fn cards_page(shown: &str) -> String {
    CARDS.replace("SHOWN", shown)
}

const CARDS: &str = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
type Likes = {likes:Default<number,0>};
const like = handler<{},Likes>((_,s)=>{s.likes = s.likes + 1;});
const Card = pattern((s:PatternState<Likes>)=>({like:like(s), likes:s.likes, [UI]:<b>{s.likes}</b>}));
type CardRef = InstanceRef<{likes:number; like:Verb<{}>}>;
type State = {
    cards:Default<{title:string; card:CardRef}[],[]>;
    notes:Default<{text:string}[],[]>;
    hits:Default<number,0>;
};
const add = handler<void,State>((_,s)=>{const card:CardRef = Card({}); s.cards.push({title:"A card",card});});
const note = handler<void,State>((_,s)=>{s.notes.push({text:"A note"});});
const hit = handler<void,State>((_,s)=>{s.hits = s.hits + 1;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), note:note(s), hit:hit(s), count:s.cards.length,
    [UI]:<div>
        <button onClick={add(s)}>Add</button><button onClick={note(s)}>Note</button>
        <button onClick={hit(s)}>Hit</button><p>{s.hits} {s.notes.length}</p>
        {s.cards.map(entry=><p>{SHOWN}</p>)}
    </div>
}));
"#;

/// A page that lists plain rows. A press on it shows whether the measurement
/// itself depends on the size.
const ROWS: &str = r#"
import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {rows:Default<{votes:number}[],[]>; hits:Default<number,0>};
const add = handler<void,State>((_,s)=>{s.rows.push({votes:0});});
const hit = handler<void,State>((_,s)=>{s.hits = s.hits + 1;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), hit:hit(s), count:s.rows.length,
    [UI]:<div>
        <button onClick={add(s)}>Add</button><button onClick={hit(s)}>Hit</button>
        <p>{s.hits}</p>{s.rows.map(row=><p>{row.votes}</p>)}
    </div>
}));
"#;

/// The file with the accepted growth, from the server's crate.
const FILE: &str = "tests/support/work_of_a_press.json";

/// The variable that writes the measured growth to the file.
const ACCEPT: &str = "CF_ACCEPT_WORK";

/// What the server counted for one press.
type Counts = BTreeMap<&'static str, u64>;

/// What each added item adds to each count.
type Growth = BTreeMap<String, f64>;

/// The accepted growth of one press.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Accepted {
    /// Why the press grows, or what will repair it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    reason: String,
    growth: Growth,
}

/// Reads the counts of the last events in the log, one for each press. Events
/// must be all that the space did since the last page opened, `sent` in number.
/// The server has to have stopped, so that no line is missing.
fn last_events(log: &Path, sent: usize, count: usize) -> Vec<Counts> {
    let text = fs::read_to_string(log).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let opened = lines
        .iter()
        .rposition(|line| line["request"] == "subscribe");
    let events: Vec<_> = lines[opened.unwrap()..]
        .iter()
        .filter(|line| line["request"] == "event")
        .collect();
    assert_eq!(events.len(), sent, "One line for each press");
    let number = |value: &serde_json::Value| value.as_u64().unwrap();
    events[events.len() - count..]
        .iter()
        .map(|line| {
            let writer = &line["writer"];
            Counts::from([
                ("projections", number(&line["projections"])),
                ("rows_read", number(&line["rows_read"])),
                ("writer_rows_read", number(&writer["rows_read"])),
                ("transactions", number(&writer["transactions"])),
                ("syncs", number(&writer["syncs"])),
            ])
        })
        .collect()
}

/// A page of an installed pattern. Person 1 presses on it, and `others` watch.
struct Pages {
    desk: Desk,
    root: App,
    app: App,
    tab: Socket,
    others: Vec<Socket>,
    sent: u32,
}

impl Pages {
    /// Installs a pattern as an instance beside the root.
    async fn install(source: &str) -> Self {
        let (mut desk, root) = Desk::rooted(PAGE).await;
        let app = desk.install(source).await;
        let n = desk.next();
        let everyone = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
        commit(&mut desk.owner, desk.space, n, everyone).await;
        let url = format!("ws://{}/ws", desk.server.addr);
        Self {
            tab: socket::authenticate_url(url, 1).await,
            desk,
            root,
            app,
            others: Vec::new(),
            sent: 0,
        }
    }

    /// Opens the page in the browser of person 1 and of other people.
    async fn open(&mut self, others: u64) {
        let url = format!("ws://{}/ws", self.desk.server.addr);
        for person in (0..others).map(|n| 20 + n as u8) {
            let tab = socket::authenticate_url(url.clone(), person).await;
            self.others.push(tab);
        }
        for tab in std::iter::once(&mut self.tab).chain(&mut self.others) {
            let (space, instance) = self.app.address;
            let reply = exchange(tab, subscription(space, instance, self.app.page)).await;
            let reply = ServerMessage::decode(&reply).unwrap();
            assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        }
    }

    /// Prepares the event that a press sends to an instance.
    async fn event(&mut self, target: Space, verb: &str) -> EventMessage {
        let n = self.desk.next();
        unit_event(&mut self.desk.owner, target, verb, n).await
    }

    /// Sends the event as a new press, and waits until it is saved.
    async fn send(&mut self, event: &EventMessage, mut changed: bool) {
        self.sent += 1;
        let mut event = event.clone();
        event.client_event_id = self.sent.to_le_bytes().repeat(8);
        event.created_at_ms = now() as f64;
        let bytes = ClientMessage::Event(event.clone()).encode().unwrap();
        let message = Message::Binary(bytes.into());
        self.tab.send(message.clone()).await.unwrap();
        let mut saved = false;
        while !(saved && changed) {
            let frame = frame(&mut self.tab).await;
            changed |= !frame.deltas.is_empty();
            for outcome in &frame.outcomes {
                assert_eq!(outcome.client_event_id, event.client_event_id);
                if let Outcome::Busy { retry_after_ms } = outcome.kind {
                    // The presses of one person came too fast. The server did
                    // no work for this one, and says when to send it again.
                    tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
                    self.tab.send(message.clone()).await.unwrap();
                    continue;
                }
                assert!(refused(&outcome.kind).is_none(), "{outcome:?}");
                saved = true;
            }
        }
    }

    /// Presses on the open page, and waits until every person has the change.
    /// So no delivery is left for the next press.
    async fn press(&mut self, event: &EventMessage) {
        self.send(event, false).await;
        for other in &mut self.others {
            assert!(!frame(other).await.deltas.is_empty());
        }
    }
}

async fn frame(tab: &mut Socket) -> FrameMessage {
    let message = ServerMessage::decode(&receive(tab).await).unwrap();
    let ServerMessage::Frame(frame) = message else {
        panic!("Expected a frame, got {message:?}")
    };
    frame
}

/// Counts each press on a page with `items` items that `others` have open.
#[tokio::main]
async fn count(log: &Path, source: &str, presses: &[&str], items: u64, others: u64) -> Vec<Counts> {
    fs::write(log, []).unwrap();
    let mut pages = Pages::install(source).await;
    let page = pages.app.address;
    let add = pages.event(page, "add").await;
    for _ in 0..items {
        // Nobody has the page open yet, so no change arrives.
        pages.send(&add, true).await;
    }
    let mut events = Vec::new();
    for &verb in presses {
        // Only a card has this verb.
        let target = match verb {
            "like" => cards(&pages.desk, &[&pages.root, &pages.app])[0],
            _ => page,
        };
        events.push(pages.event(target, verb).await);
    }
    pages.open(others).await;
    // The first press of a kind can also do work that is done only once.
    for event in events.iter().chain(&events) {
        pages.press(event).await;
    }
    drop((pages.tab, pages.others));
    pages.desk.server.stop().await;
    last_events(log, 2 * presses.len(), presses.len())
}

/// Adds the growth of each press between two sizes.
fn measure(
    found: &mut BTreeMap<String, Growth>,
    presses: &[&str],
    (page, item): (&str, &str),
    sizes: [u64; 2],
    counts: impl Fn(u64) -> Vec<Counts>,
) {
    let [small, large] = sizes.map(&counts);
    let added = (sizes[1] - sizes[0]) as f64;
    for ((press, before), after) in presses.iter().zip(small).zip(large) {
        let name = format!("`{press}` on {page}, for each {item}");
        eprintln!(
            "{name}\n  {}: {before:?}\n  {}: {after:?}",
            sizes[0], sizes[1]
        );
        let growth = before.into_iter().map(|(count, n)| {
            let each = (after[count] as f64 - n as f64) / added;
            (count.to_owned(), (each * 100.0).round() / 100.0)
        });
        found.insert(name, growth.collect());
    }
}

/// Lists what differs from the accepted growth, one line for each number. The
/// first list makes the test fail. The second has the numbers that became lower.
fn differences(
    accepted: &BTreeMap<String, Accepted>,
    found: &BTreeMap<String, Growth>,
) -> [Vec<String>; 2] {
    let (mut lines, mut lower) = (Vec::new(), Vec::new());
    for (press, growth) in found {
        let Some(old) = accepted.get(press) else {
            lines.push(format!("{press}: has no accepted growth"));
            continue;
        };
        for (count, new) in growth {
            match old.growth.get(count) {
                Some(old) if old == new => {}
                Some(old) if new < old => lower.push(format!(
                    "{press}: `{count}` is {new}, which is less than the accepted {old}"
                )),
                Some(old) => lines.push(format!(
                    "{press}: `{count}` is {new}, which is more than the accepted {old}"
                )),
                None => lines.push(format!("{press}: `{count}` is {new} and not accepted")),
            }
        }
        if old.reason.is_empty() && growth.values().any(|&each| each != 0.0) {
            lines.push(format!(
                "{press}: grows, and the file has no `reason` for it"
            ));
        }
    }
    let gone = accepted.keys().filter(|press| !found.contains_key(*press));
    lines.extend(gone.map(|press| format!("{press}: is accepted but was not measured")));
    [lines, lower]
}

/// Writes the measured growth and keeps the reasons of presses that still grow.
fn accept(mut accepted: BTreeMap<String, Accepted>, found: BTreeMap<String, Growth>) {
    let next: BTreeMap<_, _> = found
        .into_iter()
        .map(|(press, growth)| {
            let mut entry = accepted.remove(&press).unwrap_or_default();
            if growth.values().all(|&each| each == 0.0) {
                entry.reason.clear();
            }
            entry.growth = growth;
            (press, entry)
        })
        .collect();
    let text = serde_json::to_string_pretty(&next).unwrap();
    fs::write(FILE, text + "\n").unwrap();
}

#[test]
fn a_press_does_only_the_accepted_work_for_each_item() {
    // The independent check of each load reads every row again.
    if env::var_os("CF_CHECK_LOADS").is_some() {
        return;
    }
    let Some(log) = env::var_os("CF_WORK_LOG") else {
        // The server reads the path of its log once in a process.
        let dir = tempfile::tempdir().unwrap();
        let name = "work_of_a_press::a_press_does_only_the_accepted_work_for_each_item";
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("CF_WORK_LOG", dir.path().join("work.jsonl"))
            .status()
            .unwrap();
        assert!(status.success(), "The message is above");
        return;
    };
    let log = Path::new(&log);
    let mut found = BTreeMap::new();
    let presses = ["hit", "note", "add"];
    let titles = cards_page("entry.title");
    let page = ("a page that lists cards", "card");
    measure(&mut found, &presses, page, [10, 100], |n| {
        count(log, &titles, &presses, n, 0)
    });
    let presses = ["hit", "note", "like", "add"];
    let numbers = cards_page("entry.card.likes");
    let page = ("a page that shows a number of each card", "card");
    measure(&mut found, &presses, page, [10, 100], |n| {
        count(log, &numbers, &presses, n, 0)
    });
    let presses = ["hit", "add"];
    measure(
        &mut found,
        &presses,
        ("a page of rows", "row"),
        [10, 100],
        |n| count(log, ROWS, &presses, n, 0),
    );
    // The server computes open pages in groups and takes readers of the store for
    // each group. The size of a group depends on the number of processors, so the
    // pages of ten other people would have other counts on another machine. Five
    // pages are one group on four processors or more.
    measure(
        &mut found,
        &["hit"],
        ("an open page", "other person"),
        [1, 4],
        |n| count(log, ROWS, &["hit"], 10, n),
    );

    let accepted: BTreeMap<String, Accepted> =
        serde_json::from_str(include_str!("work_of_a_press.json")).unwrap();
    if env::var_os(ACCEPT).is_some() {
        return accept(accepted, found);
    }
    let [lines, lower] = differences(&accepted, &found);
    if !lower.is_empty() {
        eprintln!(
            "A press does less work than `{FILE}` accepts:\n  {}\nRun this test with \
             `{ACCEPT}=1` in `runtime/core`, which writes the new numbers, and commit the file.",
            lower.join("\n  ")
        );
    }
    assert!(
        lines.is_empty(),
        "The work of a press grows more than `{FILE}` accepts:\n  {}\nIf the change is \
         intended, run this test with `{ACCEPT}=1` in `runtime/core`, which writes the new \
         numbers, and commit the file.",
        lines.join("\n  ")
    );
}

#[test]
fn differences_name_the_press_with_its_old_and_new_number() {
    let growth = |rows| Growth::from([("rows_read".to_owned(), rows)]);
    let accepted = |rows, reason: &str| {
        let entry = Accepted {
            reason: reason.into(),
            growth: growth(rows),
        };
        BTreeMap::from([("Count".to_owned(), entry)])
    };
    let found = |rows| BTreeMap::from([("Count".to_owned(), growth(rows))]);
    let check = |accepted, found, lines: &[&str], lower: &[&str]| {
        let [found_lines, found_lower] = differences(&accepted, &found);
        assert_eq!(found_lines, lines);
        assert_eq!(found_lower, lower);
    };

    check(accepted(0.0, ""), found(0.0), &[], &[]);
    check(accepted(26.0, "Known"), found(26.0), &[], &[]);
    let more = "Count: `rows_read` is 26, which is more than the accepted 2";
    check(accepted(2.0, "Known"), found(26.0), &[more], &[]);
    let less = "Count: `rows_read` is 0, which is less than the accepted 26";
    check(accepted(26.0, "Known"), found(0.0), &[], &[less]);
    let reason = "Count: grows, and the file has no `reason` for it";
    check(accepted(26.0, ""), found(26.0), &[reason], &[]);
    let new = "Count: has no accepted growth";
    check(BTreeMap::new(), found(0.0), &[new], &[]);
    let gone = "Count: is accepted but was not measured";
    check(accepted(0.0, ""), BTreeMap::new(), &[gone], &[]);
}

/// A newest-first list of 50 messages. `HOLDS` can add a field that refers to one.
const MAIL: &str = r#"
import {pattern,handler,UI,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
interface Message {subject:string; body:string; sentAt:number; read:Default<boolean,false>}
type State = {messages:Default<Message[],[]>; count:Default<number,0>; presses:PerUser<Default<number,0>>HOLDS};
const add = handler<void,State>((_,s)=>{
    const from = s.count;
    for (let i = 1; i <= 100; i += 1) {
        const n = from + i;
        s.messages.push({subject:`Message ${n}`, body:`This is generated text number ${n}.`, sentAt:n});
    }
    s.count = from + 100;
});
const mark = handler<{message:Message},State>(({message})=>{ message.read = !message.read; });
const hit = handler<void,State>((_,s)=>{ s.presses += 1; });
export const Page = pattern((s:PatternState<State>)=>{
    const marked = mark(s);
    return {
        add:add(s), hit:hit(s), mark:mark(s), count:s.count,
        [UI]:<main><b>{s.presses}</b>
            {s.messages.toSorted((a,b)=>b.sentAt-a.sentAt).slice(0,50).map(message=><p>
                {message.subject}<button onClick={()=>marked({message})}>{message.read ? "read" : "new"}</button>
            </p>)}</main>
    };
});
"#;

/// The identifiers of the rows in the one table that has `count` of them.
fn row_ids(desk: &Desk, count: u64) -> Vec<[u8; 32]> {
    let database = desk.database();
    let mut tables = database
        .prepare("SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c WHERE m.type='table' AND c.name='id'")
        .unwrap();
    let names: Vec<String> = tables
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for name in names {
        let Ok(mut query) = database.prepare(&format!("SELECT id FROM \"{name}\" ORDER BY rowid"))
        else {
            continue;
        };
        let ids: Result<Vec<[u8; 32]>, _> =
            query.query_map([], |row| row.get(0)).unwrap().collect();
        if let Ok(ids) = ids
            && ids.len() as u64 == count
        {
            eprintln!("PROFILE rows are in {name}");
            return ids;
        }
    }
    panic!("no table with {count} rows")
}

/// Never merge this. It prints where a press on a mail page spends its time.
#[tokio::test(flavor = "multi_thread")]
async fn profile_a_press_on_a_mail_page() {
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::Type,
    };
    for holds in ["", "; selected:PerUser<Message|undefined>"] {
        for size in [100, 10_000] {
            let mut pages = Pages::install(&MAIL.replace("HOLDS", holds)).await;
            let page = pages.app.address;
            let add = pages.event(page, "add").await;
            for _ in 0..size / 100 {
                pages.send(&add, true).await;
            }
            let hit = pages.event(page, "hit").await;
            let mut mark = pages.event(page, "mark").await;
            let ids = row_ids(&pages.desk, size);
            let described = super::cross_space_verbs::described(&mut pages.desk.owner, page).await;
            let export = described.exports.iter().find(|e| e.name == "mark").unwrap();
            let Some(Type::Record(fields)) = &export.event else {
                panic!("{export:?}")
            };
            let Type::Reference(relation) = fields[0].ty else {
                panic!("{export:?}")
            };
            let message = Argument::Row(relation, ids[ids.len() - 10]);
            mark.arguments = encode_arguments(&[(fields[0].id, message)].into()).unwrap();
            pages.open(0).await;
            for round in 0..4 {
                for (name, event) in [("hit", &hit), ("mark", &mark)] {
                    eprintln!(
                        "PROFILE == {size} rows, holds {:?}, {name} {round}",
                        !holds.is_empty()
                    );
                    let from = std::time::Instant::now();
                    pages.press(event).await;
                    eprintln!("PROFILE press took {:?}", from.elapsed());
                }
            }
            let process = std::process::id().to_string();
            let file = env::temp_dir().join(format!("mark-{size}-{}", !holds.is_empty()));
            let mut sampler = if cfg!(target_os = "linux") {
                let mut perf = Command::new("perf");
                perf.args(["record", "-F", "499", "--call-graph", "dwarf,16384", "-p"])
                    .args([&process, "-o"])
                    .arg(&file)
                    .args(["--", "sleep", "10"]);
                perf
            } else {
                let mut sample = Command::new("sample");
                sample.args([&process, "10", "-file"]).arg(&file);
                sample
            };
            let sampled = sampler.spawn();
            eprintln!(
                "PROFILE samples in {}: {:?}",
                file.display(),
                sampled.is_ok()
            );
            let from = std::time::Instant::now();
            let mut presses = 0;
            eprintln!("PROFILE quiet");
            while from.elapsed() < Duration::from_secs(12) {
                pages.press(&mark).await;
                presses += 1;
            }
            eprintln!(
                "PROFILE {presses} marks, {:?} each",
                from.elapsed() / presses
            );
            if let Ok(mut child) = sampled {
                child.wait().unwrap();
            }
            drop((pages.tab, pages.others));
            pages.desk.server.stop().await;
        }
    }
}
