//! Counts the work of a press at two sizes of its page.
//!
//! A press should cost the same however much else the page lists and however
//! many people have it open. A time cannot show this on a busy machine, but the
//! server's own counts are equal in every run. Each press runs at two sizes, and
//! the difference, divided by the number of added items, is its growth.
//! `work_of_a_press.json` holds the accepted growth of each press. A press whose
//! growth is not 0 also has a reason there.

use std::{
    collections::BTreeMap,
    env,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Duration,
};

use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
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

/// Reads the events in the log, one for each press. Events
/// must be all that the space did since the last page opened, `sent` in number.
/// The server has to have stopped, so that no line is missing.
fn press_log(log: &Path, sent: usize) -> Vec<serde_json::Value> {
    let text = fs::read_to_string(log).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let opened = lines
        .iter()
        .rposition(|line| line["request"] == "subscribe");
    let events: Vec<_> = lines
        .into_iter()
        .skip(opened.unwrap())
        .filter(|line| line["request"] == "event")
        .collect();
    assert_eq!(events.len(), sent, "One line for each press");
    events
}

/// Counts the work of the last presses, after the warmup.
fn last_events(log: &Path, sent: usize, count: usize) -> Vec<Counts> {
    let events = press_log(log, sent);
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
    async fn install(source: &str, parts: bool) -> Self {
        let (mut desk, root) = Desk::rooted(PAGE).await;
        let app = desk.install(source).await;
        let n = desk.next();
        let everyone = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
        commit(&mut desk.owner, desk.space, n, everyone).await;
        let url = format!("ws://{}/ws", desk.server.addr);
        Self {
            tab: if parts {
                socket::open_with_features(
                    url,
                    1,
                    socket::browser(),
                    None,
                    vec!["base".into(), "parts".into(), "list-reason".into()],
                )
                .await
                .0
            } else {
                socket::authenticate_url(url, 1).await
            },
            desk,
            root,
            app,
            others: Vec::new(),
            sent: 0,
        }
    }

    /// Adds the rows while nobody has the page open.
    async fn fill(&mut self, items: u64) {
        let add = self.event(self.app.address, "add").await;
        for _ in 0..items {
            self.send(&add, true).await;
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
async fn count(
    log: &Path,
    source: &str,
    presses: &[&str],
    items: u64,
    others: u64,
    parts: bool,
) -> Vec<Counts> {
    fs::write(log, []).unwrap();
    let mut pages = Pages::install(source, parts).await;
    let page = pages.app.address;
    pages.fill(items).await;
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

/// Only the page itself can need a projection on a change to an unopened
/// card. Counting the page's work includes the checks on the event.
#[tokio::main]
async fn like_without_opening_the_card(log: &Path, items: u64) -> (u64, u64, u64) {
    fs::write(log, []).unwrap();
    let mut pages = Pages::install(&cards_page("entry.card"), true).await;
    pages.fill(items).await;
    let card = cards(&pages.desk, &[&pages.root, &pages.app])[0];
    let like = pages.event(card, "like").await;
    pages.open(0).await;
    // Only the receipt comes back. Count the second press, as in count().
    pages.send(&like, true).await;
    pages.send(&like, true).await;
    drop(pages.tab);
    pages.desk.server.stop().await;
    let entries = press_log(log, 2);
    let entry = &entries[1];
    let total =
        |name: &str| entry[name].as_u64().unwrap() + entry["writer"][name].as_u64().unwrap();
    (
        entry["projections"].as_u64().unwrap(),
        total("rows_read"),
        total("read_steps"),
    )
}

/// Counts rows loaded from memory too. The test runs alone in its process,
/// with one page open, and each press waits for its own delivery.
#[tokio::main]
async fn count_typing(log: &Path, items: u64) -> Vec<Counts> {
    static ROWS_LOADED: AtomicUsize = AtomicUsize::new(0);
    OBSERVER.get_or_init(|| {
        |event| {
            if let Observation::Rows(rows) = event {
                ROWS_LOADED.fetch_add(rows, Relaxed);
            }
        }
    });
    fs::write(log, []).unwrap();
    let mut pages = Pages::install(typed_fields::EDITORS, false).await;
    pages.fill(items).await;
    ROWS_LOADED.store(0, Relaxed);
    pages.open(0).await;
    assert!(
        ROWS_LOADED.load(Relaxed) >= items as usize,
        "The page must load the list"
    );
    let first = typed_fields::refresh(&pages.tab, &pages.app, 1, 1, "draft", "a");
    let next = typed_fields::refresh(&pages.tab, &pages.app, 2, 1, "draft", "ab");
    pages.press(&first).await;
    ROWS_LOADED.store(0, Relaxed);
    pages.press(&next).await;
    let loaded = ROWS_LOADED.load(Relaxed);
    drop(pages.tab);
    pages.desk.server.stop().await;
    let mut counts = last_events(log, 2, 1);
    assert!(
        counts[0]["projections"] > 0,
        "Expected a directory projection"
    );
    counts[0].insert("rows_loaded", loaded as u64);
    counts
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
    let shown = cards_page("entry.card");
    if env::var_os("CF_CHECK_LOADS").is_some() {
        // The independent load reads the rows again. Its counts do not
        // measure production work, but each added card must still cost
        // the same number of reads, down to a single row.
        let presses = ["hit", "note", "add"];
        let [small, middle, large] =
            [10, 55, 100].map(|n| count(log, &shown, &presses, n, 0, false));
        for (i, press) in presses.iter().enumerate() {
            let rows = [&small, &middle, &large].map(|counts| counts[i]["rows_read"]);
            eprintln!("{press} on 10, 55 and 100 cards with load checks: {rows:?}");
            assert_eq!(rows[0] + rows[2], 2 * rows[1], "{press}: {rows:?}");
        }
        return;
    }
    let small = like_without_opening_the_card(log, 1);
    let large = like_without_opening_the_card(log, 20);
    assert!(large.0 <= 1, "The page projected its cards: {large:?}");
    assert_eq!(large, small, "The other cards added SQLite work");
    let mut found = BTreeMap::new();
    let presses = ["hit", "note", "add"];
    let titles = cards_page("entry.title");
    let page = ("a page that lists cards", "card");
    measure(&mut found, &presses, page, [10, 100], |n| {
        count(log, &titles, &presses, n, 0, false)
    });
    let presses = ["hit", "note", "like", "add"];
    let numbers = cards_page("entry.card.likes");
    let page = ("a page that shows a number of each card", "card");
    measure(&mut found, &presses, page, [10, 100], |n| {
        count(log, &numbers, &presses, n, 0, false)
    });
    for (parts, name) in [
        (false, "a page that draws cards"),
        (true, "a page that opens cards"),
    ] {
        let presses = ["hit", "note", "add"];
        measure(&mut found, &presses, (name, "card"), [10, 100], |n| {
            count(log, &shown, &presses, n, 0, parts)
        });
    }
    let presses = ["hit", "add"];
    measure(
        &mut found,
        &presses,
        ("a page of rows", "row"),
        [10, 100],
        |n| count(log, ROWS, &presses, n, 0, false),
    );
    measure(
        &mut found,
        &["type"],
        ("a page of rows", "row"),
        [10, 100],
        |n| count_typing(log, n),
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
        |n| count(log, ROWS, &["hit"], 10, n, false),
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
