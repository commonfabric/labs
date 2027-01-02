//! Pages of two servers whose stores differ only in what one person may not read.
//!
//! Both servers get the same presses. Only the first person's private numbers
//! differ. They decide how many private rows there are, what private fields hold
//! and which branch a handler takes. Each message to the second person's page must
//! be the same on both servers (LABEL-35, LABEL-41).
//!
//! The comparison leaves out the space's position. It counts every commit, also
//! one that the reader may not know of, which LABEL-81 forbids.
//!
//! A handler that needs every row of a list may tell a reader that one is withheld,
//! and nothing more (LABEL-85). So the second person presses such a handler only
//! where both servers withhold a row.
//!
//! The first person also reads the second person's reviews. Something private can
//! decide that a handler of the first person changes them. The second person would
//! see that, so the server refuses it (LABEL-131).
//!
//! At the end of a case, each person's page must also show the same after a restart
//! of the server, which has then kept nothing from the presses. And a page that was
//! open during the presses must show the same as one that is opened after them.
//!
//! `PAIRED_PAGES` is the number of generated pages, and `PAIRED_FROM` the first
//! seed. Use them for a longer run or to repeat one seed. The default includes
//! seed 113, where a list cannot be computed and has also left out a row. Only the
//! first of the two may show.
use super::*;
use commonfabric_core_abi::Core;
use commonfabric_core_exec::Datum;
use commonfabric_core_ir::{
    identity::Id,
    plan::{RelationId, UnavailableReason, ViewId},
};
use commonfabric_core_kernel::Label;
use commonfabric_core_protocol::{
    payload::{Changes, Edit, Field, read_edits},
    wire::Reader,
};
use commonfabric_core_server::protocol::{
    ClientMessage, FirstMessage, FrameMessage, ServerMessage, SubscribeMessage, ViewWindow,
    WindowMessage,
};
use commonfabric_core_testgen::choices::Choices;
use futures_util::{SinkExt, StreamExt};
use std::{collections::BTreeMap, time::Duration};
use tokio_tungstenite::tungstenite::Message;

/// The first person, whose private values differ, and the one who looks.
const ADA: u8 = 1;
const BEN: u8 = 2;

const PAGE: &str = r#"
import {
  type AllowListingSkip, type AnyOf, type Confidential, type CurrentPrincipal, type Default, handler,
  hasError, listWithSkip, pattern, type PatternState, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Ada = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "ADA" }];
type OwnOrAda = readonly [AnyOf<readonly [
  { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal },
  { type: "https://commonfabric.org/cfc/atom/User"; subject: "ADA" },
]>];
interface Note { text: string; rank: number }
interface Task { title: string; rank: number; hint: Confidential<string, Ada> }
interface State {
  title: Default<string, "List">;
  names: Default<string[], []>;
  tasks: AllowListingSkip<Default<Task[], []>>;
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;
  drafts: AllowListingSkip<Confidential<Default<Note[], []>, Ada>>;
  secret: Confidential<Default<number, 0>, Ada>;
  own: PerUser<Confidential<Default<string, "">, Own>>;
  reviews: AllowListingSkip<Confidential<Default<Note[], []>, OwnOrAda>>;
}
interface Press { text: string; n: Confidential<number, Own> }
interface Words { text: string }
const checked = (text: string): boolean => {
  if (text.startsWith("bad")) throw new Error("bad");
  return true;
};
const write = handler<Press, State>(({ text, n }, s) => {
  for (let i = 0; i < n; i++) s.notes.push({ text: `${text} ${i}`, rank: n * 7 % 5 });
});
const draft = handler<Press, State>(({ text, n }, s) => {
  if (n > 2) s.drafts.push({ text, rank: n });
});
const drop = handler<Press, State>(({ n }, s) => {
  for (const note of s.drafts.filter((d) => d.rank < n)) s.drafts.remove(note);
});
const assign = handler<Words, State>(({ text }, s) => {
  s.tasks.push({ title: text, rank: text.length * 5 % 7, hint: "none" });
});
const hint = handler<Press, State>(({ n }, s) => {
  for (const task of s.tasks) task.hint = `hint ${n}`;
});
const hide = handler<Press, State>(({ n }, s) => { s.secret = n; });
const keep = handler<Press, State>(({ text, n }, s) => { s.own = `${text} ${n}`; });
const rename = handler<Words, State>(({ text }, s) => { s.title = text; });
const name = handler<Words, State>(({ text }, s) => { s.names = [...s.names, text]; });
const leak = handler<Press, State>(({ text, n }, s) => {
  for (const note of s.notes) if (note.rank > n) s.title = text;
});
const tell = handler<Press, State>(({ text, n }, s) => { if (n > 2) s.names = [...s.names, text]; });
const count = handler<Words, State>(({ text }, s) => {
  if (s.notes.length > 2) throw new Error("full");
  s.title = text;
});
const review = handler<Words, State>(({ text }, s) => { s.reviews.push({ text, rank: text.length }); });
const mend = handler<Press, State>(({ text, n }, s) => {
  if (n > 1) for (const review of s.reviews) review.text = text;
});
const clear = handler<Press, State>(({ n }, s) => {
  if (n > 1) for (const review of s.reviews) s.reviews.remove(review);
});
const Card = pattern((s: PatternState<{ name: string; open: Default<boolean, false> }>) => ({
  [UI]: <section>{s.name}{s.open && <b>open</b>}</section>,
}));
export default pattern((s: PatternState<State>) => ({
  write: write(s), draft: draft(s), drop: drop(s), assign: assign(s), hint: hint(s), hide: hide(s),
  keep: keep(s), rename: rename(s), name: name(s), leak: leak(s), tell: tell(s), count: count(s),
  review: review(s), mend: mend(s), clear: clear(s),
  [UI]: <main>
    BODY
  </main>,
}));
"#;

const VERBS: [&str; 12] = [
    "write", "draft", "drop", "assign", "hint", "hide", "keep", "rename", "name", "leak", "tell",
    "count",
];

/// What the first person presses at the end, where the second person adds reviews.
const REVIEW_VERBS: [&str; 3] = ["review", "mend", "clear"];

/// Each page has one of these parts too.
const REVIEW_PARTS: [&str; 3] = [
    "{listWithSkip(s.reviews).map((review) => <p>{review.text}</p>)}",
    "{listWithSkip(s.reviews).filter((review) => review.rank > 3).map((review) => <b>{review.text}</b>)}",
    "{listWithSkip(s.reviews).toSorted((a, b) => b.rank - a.rank).slice(0, 2).map((review) => <p>{review.text}</p>)}",
];

/// Parts of a page. Some show what the second person may read, and some use
/// private values, so that the server leaves out a row or refuses the page.
const PARTS: [&str; 34] = [
    "<h1>{s.title}</h1>",
    r#"<p>{s.names.join(", ")}</p>"#,
    "{s.names.map((name) => <i>{name}</i>)}",
    "{s.tasks.map((task) => <p>{task.title}</p>)}",
    "{s.tasks.toSorted((a, b) => b.rank - a.rank).slice(0, 2).map((task) => <p>{task.title}</p>)}",
    "{s.tasks.filter((task) => task.rank > 2).map((task) => <p>{task.title}</p>)}",
    "<p>{s.tasks.length}</p>",
    "{listWithSkip(s.notes).map((note) => <p>{note.text}</p>)}",
    "{listWithSkip(s.notes).toSorted((a, b) => b.rank - a.rank).slice(0, 2).map((note) => <p>{note.text}</p>)}",
    "{listWithSkip(s.notes).filter((note) => note.rank > 1).map((note) => <p>{note.rank}</p>)}",
    "{listWithSkip(s.notes).map((note) => <Card name={note.text} />)}",
    "{listWithSkip(s.notes).filter((note) => checked(note.text)).map((note) => <p>{note.text}</p>)}",
    "{listWithSkip(s.notes).slice(-1).map((note) => <p>{note.text}</p>)}",
    r#"<p>{s.tasks.at(0)?.title ?? "none"}</p>"#,
    "{listWithSkip(s.notes).map((note) => <p>{s.tasks.filter((task) => task.rank > note.rank).length}</p>)}",
    r#"{s.own !== "" && <em>{s.own}</em>}"#,
    "{s.tasks.map((task) => <Card name={task.title} />)}",
    "{s.tasks.filter((task) => task.title === s.title).map((task) => <p>{task.rank}</p>)}",
    "{s.tasks.filter((task) => task.title.includes(s.title)).map((task) => <p>{task.rank}</p>)}",
    "{s.names.map((name) => <p>{s.tasks.filter((task) => task.title === name).length}</p>)}",
    "{listWithSkip(s.notes).filter((note) => note.text === `${s.title} 0`).map((note) => <p>{note.rank}</p>)}",
    "{listWithSkip(s.notes).filter((note) => note.rank === 2).map((note) => <p>{note.text}</p>)}",
    r#"<p>{s.tasks.find((task) => task.rank === 1)?.title ?? "none"}</p>"#,
    r#"{s.tasks.some((task) => task.title === "tea") && <p>tea</p>}"#,
    "<p>{s.tasks.reduce((sum, task) => sum + task.rank, 0)}</p>",
    "{listWithSkip(s.notes).filter((note) => s.tasks.some((task) => task.rank === note.rank)).map((note) => <p>{note.text}</p>)}",
    "{listWithSkip(s.drafts).map((draft) => <p>{draft.text}</p>)}",
    "{listWithSkip(s.drafts).filter((draft) => checked(draft.text)).map((draft) => <p>{draft.text}</p>)}",
    "{s.tasks.map((task) => <p>{task.title}<i>{task.hint}</i></p>)}",
    "{s.secret > 2 && <p>many</p>}",
    "{s.tasks.filter((task) => task.hint !== \"\").map((task) => <p>{task.title}</p>)}",
    "{s.tasks.filter((task) => task.hint === s.title).map((task) => <p>{task.title}</p>)}",
    "{s.tasks.filter((task) => task.rank > 2 && task.hint === \"hint 2\").map((task) => <p>{task.title}</p>)}",
    "{s.tasks.filter((task) => task.rank > 5 && task.hint === s.title).map((task) => <p>{task.title}</p>)}",
];

/// The parts from this one on read what the second person never may.
const PRIVATE_PARTS: usize = 26;

/// What a person presses. `n` is private to them and can differ per server.
struct Press {
    person: u8,
    verb: &'static str,
    text: String,
    n: [i64; 2],
}

/// One server with the second person's open page, if it was not refused.
struct Side {
    addr: std::net::SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
    dir: tempfile::TempDir,
    writers: [socket::Socket; 2],
    page: socket::Socket,
    /// Reads what the first person's page receives.
    other: Option<tokio::task::JoinHandle<()>>,
    requests: u32,
}

/// The time of a press. Both servers get the same one.
fn now() -> f64 {
    let now = std::time::SystemTime::now();
    let since = now.duration_since(std::time::UNIX_EPOCH).unwrap();
    since.as_millis() as f64
}

async fn next(tab: &mut socket::Socket) -> ServerMessage {
    tokio::time::timeout(Duration::from_secs(60), socket::receive(tab))
        .await
        .expect("The server did not answer")
}

/// Opens a page and returns the first message.
async fn subscribe(tab: &mut socket::Socket, view: u32, id: u32) -> ServerMessage {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: id,
        request_id: id,
        space: installed::id(7).to_vec(),
        instance: tab.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    let bytes = request.encode().unwrap();
    tab.send(Message::Binary(bytes.into())).await.unwrap();
    next(tab).await
}

/// What a page shows after the messages that it received.
#[derive(Debug, Default, PartialEq)]
struct Shown(BTreeMap<(ViewId, u32), List>);

#[derive(Debug, Default, PartialEq)]
struct List {
    existence: Label,
    reason: Option<UnavailableReason>,
    order: Vec<Id>,
    /// Rows that only support the others have the list that they are from.
    rows: BTreeMap<(Option<RelationId>, Id), Row>,
}

#[derive(Debug, Default, PartialEq)]
struct Row {
    label: Label,
    fields: BTreeMap<u32, Field>,
}

impl Shown {
    fn after(message: &ServerMessage) -> Option<Self> {
        let ServerMessage::First(first) = message else {
            return None;
        };
        let mut shown = Self::default();
        let mut read = Reader::payload(&first.rows);
        assert_eq!(read.u32().unwrap(), 0);
        shown.apply(&read_edits(&mut read).unwrap());
        Some(shown)
    }

    /// Applies a later message, which can also name the window that it answers.
    fn change(&mut self, delta: &[u8]) {
        if delta.is_empty() {
            return;
        }
        let mut read = Reader::payload(delta);
        for _ in 0..read.u32().unwrap() {
            assert_eq!(read.byte().unwrap(), 3);
            self.apply(&read_edits(&mut read).unwrap());
        }
    }

    fn apply(&mut self, changes: &Changes<Field>) {
        for (&list, edits) in changes {
            let list = self.0.entry(list).or_default();
            for edit in edits.clone() {
                match edit {
                    Edit::Existence(label) => list.existence = label,
                    Edit::Reason(reason) => list.reason = reason,
                    Edit::Remove(id) => {
                        list.order.retain(|shown| *shown != id);
                        list.rows.remove(&(None, id)).unwrap();
                    }
                    Edit::Place { id, at } => {
                        list.order.retain(|shown| *shown != id);
                        list.order.insert(at as usize, id);
                    }
                    Edit::Update {
                        support: Some(relation),
                        id,
                        label: None,
                        ..
                    } => {
                        list.rows.remove(&(Some(relation), id)).unwrap();
                    }
                    Edit::Update {
                        support,
                        id,
                        label,
                        fields,
                    } => {
                        let row = list.rows.entry((support, id)).or_default();
                        if support.is_some() {
                            row.fields.clear();
                        }
                        if let Some(label) = label {
                            row.label = label;
                        }
                        for (&field, value) in &fields {
                            match value {
                                Some(value) => row.fields.insert(field, value.clone()),
                                None => row.fields.remove(&field),
                            };
                        }
                    }
                }
            }
        }
        // A list that shows nothing is the same as none.
        self.0.retain(|_, list| *list != List::default());
    }
}

impl Side {
    /// Starts a server. If `watched` names a view, the first person has it open.
    async fn start(dir: tempfile::TempDir, plan: &CompiledPlan, watched: Option<u32>) -> Self {
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let prefix = format!("/spaces/{}", socket::hex(&[7; 32]));
        let hash = commonfabric_core_ir::plan::PlanHash(plan.plan_hash);
        let instance = socket::bootstrap(addr, &prefix, Some(hash)).await;
        let open = async |person| {
            let mut tab = socket::authenticate(addr, 7, person).await;
            tab.instance = instance;
            tab
        };
        let writers = [open(ADA).await, open(BEN).await];
        let page = open(BEN).await;
        let mut other = None;
        if let Some(view) = watched {
            let mut tab = open(ADA).await;
            subscribe(&mut tab, view, 1).await;
            other = Some(tokio::spawn(async move {
                while let Some(Ok(_)) = tab.next().await {}
            }));
        }
        Self {
            addr,
            stop,
            task,
            dir,
            writers,
            page,
            other,
            requests: 0,
        }
    }

    /// Opens the page and returns the first message.
    async fn open(&mut self, view: u32) -> ServerMessage {
        self.requests += 1;
        subscribe(&mut self.page, view, self.requests).await
    }

    /// Everything that the open page has received. The answer to a window
    /// request comes after it.
    async fn received(&mut self, page: u32) -> Vec<ServerMessage> {
        self.requests += 1;
        let asked = self.requests;
        let request = ClientMessage::Window(WindowMessage {
            sub_id: page,
            request_id: asked,
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
        });
        let bytes = request.encode().unwrap();
        self.page.send(Message::Binary(bytes.into())).await.unwrap();
        let mut messages = vec![];
        loop {
            let message = next(&mut self.page).await;
            let last = match &message {
                ServerMessage::Frame(frame) => {
                    frame.deltas.iter().any(|d| d.request_id == Some(asked))
                }
                ServerMessage::Refusal(refusal) => refusal.request_id == asked,
                _ => false,
            };
            messages.push(message);
            if last {
                return messages;
            }
        }
    }

    async fn press(
        &mut self,
        plan: &CompiledPlan,
        number: u8,
        press: &Press,
        n: i64,
        at: f64,
    ) -> Outcome {
        let hash = commonfabric_core_ir::plan::PlanHash(plan.plan_hash);
        let tab = &mut self.writers[usize::from(press.person == BEN)];
        let mut event = socket::browser_event(tab, 7, hash, &[number; 32]);
        let verb = format!("entry#{}", press.verb);
        let handlers = &plan.updated_lock.handlers.active;
        event.handler = commonfabric_core_ir::plan::HandlerId(
            *handlers
                .get(&verb)
                .unwrap_or_else(|| panic!("{verb} in {handlers:?}")),
        );
        event.created_at = at;
        let public = LabelDictionary::new().public();
        // The fields of a press are `n` and `text`, or `text` alone.
        let values = [
            Value::Number(commonfabric_core_ir::plan::Number::new(n as f64)),
            Value::Text(press.text.as_str().into()),
        ];
        let words = ["assign", "rename", "name", "count", "review"].contains(&press.verb);
        event.arguments = values
            .into_iter()
            .skip(words.into())
            .enumerate()
            .map(|(field, value)| (field as u32, Datum::new(value, public.clone())))
            .collect();
        let bytes = Core::encode_event(&event).unwrap();
        tab.send(Message::Binary(bytes.into())).await.unwrap();
        loop {
            if let ServerMessage::Frame(frame) = next(tab).await
                && let Some(outcome) = frame.outcomes.into_iter().next()
            {
                return outcome.kind;
            }
        }
    }

    /// The page as each person gets it in a new tab.
    async fn opened(&self, view: u32) -> [ServerMessage; 2] {
        let open = async |person| {
            let mut tab = socket::authenticate(self.addr, 7, person).await;
            tab.instance = self.page.instance;
            subscribe(&mut tab, view, 1).await
        };
        [open(ADA).await, open(BEN).await]
    }

    /// Stops the server and returns the folder of its store.
    async fn end(self) -> tempfile::TempDir {
        drop((self.writers, self.page));
        if let Some(other) = self.other {
            other.abort();
        }
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.dir
    }
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().unwrap())
}

/// Presses that differ per server only in the first person's private numbers.
fn presses(choices: &mut Choices) -> Vec<Press> {
    let texts = ["tea", "milk", "bad rice", "figs", "oats"];
    // In half of the cases the first person has no notes on the second server.
    let none = choices.chance(50);
    // Whether the second person has a note withheld on both servers.
    let mut withheld = false;
    (0..12)
        .map(|number| {
            let late = number >= 8;
            let share = if late { 50 } else { 70 };
            let person = if choices.chance(share) { ADA } else { BEN };
            let n = choices.below(5) as i64;
            let other = match person {
                ADA if none => 0,
                ADA => choices.below(5) as i64,
                _ => n,
            };
            // Notes are in most parts of a page, so many presses write some.
            let mut verb = if late && person == BEN {
                "review"
            } else if late {
                *choices.pick(&REVIEW_VERBS)
            } else if choices.chance(35) {
                "write"
            } else {
                VERBS[choices.below(VERBS.len())]
            };
            if person == ADA {
                withheld |= verb == "write" && n.min(other) > 0;
            } else if match verb {
                "leak" | "count" => !withheld,
                "drop" => true,
                _ => false,
            } {
                verb = "rename";
            }
            Press {
                person,
                verb,
                text: choices.pick(&texts).to_string(),
                n: [n, other],
            }
        })
        .collect()
}

/// What the cases did, which shows that they compare something.
#[derive(Default)]
struct Seen {
    committed: u64,
    opened: u64,
    refused: u64,
    changed: u64,
}

/// Both servers start from the same store, so its identifiers are the same.
fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Removes the identifier of the session, the server's clock in seconds and the
/// position of the space.
fn plain(message: &ServerMessage) -> ServerMessage {
    let mut message = message.clone();
    if let ServerMessage::First(first) = &mut message {
        first.dictionaries.identifiers[4..36].fill(0);
        first.positions.space = 0;
    }
    if let ServerMessage::Frame(frame) = &mut message {
        for delta in &mut frame.deltas {
            delta.positions.space = 0;
        }
    }
    if let ServerMessage::First(FirstMessage { dictionaries, .. })
    | ServerMessage::Frame(FrameMessage { dictionaries, .. }) = &mut message
    {
        let now = now() / 1000.0;
        for start in 0..dictionaries.identifiers.len().saturating_sub(7) {
            let clock = &mut dictionaries.identifiers[start..start + 8];
            let seconds = i64::from_le_bytes(clock.try_into().unwrap());
            if (now - seconds as f64).abs() < 60.0 {
                clock.fill(0);
            }
        }
    }
    message
}

fn same(one: &ServerMessage, other: &ServerMessage, story: &str) {
    assert_eq!(plain(one), plain(other), "{story}");
}

/// Waits for the next second if little is left of this one. A row's identifier
/// has the second in which it was created, and both servers create the rows of a
/// press in the same one.
async fn second() -> f64 {
    let left = 1_000.0 - now() % 1_000.0;
    if left < 200.0 {
        tokio::time::sleep(Duration::from_millis(left as u64 + 1)).await;
    }
    now()
}

/// Compares one case. Returns `None` if a press crossed into the next second.
async fn compare(seed: u64) -> Option<Seen> {
    let mut seen = Seen::default();
    let mut choices = Choices::seeded(seed);
    let parts = if choices.chance(85) {
        PRIVATE_PARTS
    } else {
        PARTS.len()
    };
    let mut body: Vec<_> = (0..3).map(|_| PARTS[choices.below(parts)]).collect();
    // A page cannot have the same part twice.
    body.sort_unstable();
    body.dedup();
    let watched = choices.chance(50);
    let presses = presses(&mut choices);
    body.push(*choices.pick(&REVIEW_PARTS));
    let source = PAGE
        .replace("ADA", socket::key(ADA).did().as_ref())
        .replace("BODY", &body.join("\n    "));
    let plan = compile(&source);
    let view = plan.updated_lock.views.active["entry#default.[UI]"];
    let dirs = [(); 2].map(|_| tempfile::tempdir().unwrap());
    install_source(dirs[0].path(), &source, &plan);
    installed::writer(dirs[0].path(), 7, BEN);
    copy(dirs[0].path(), dirs[1].path());
    let [one, other] = dirs;
    // The first person may read all of it. What the server keeps for their page
    // must not reach the second person's.
    let watched = watched.then_some(view);
    let mut sides = [
        Side::start(one, &plan, watched).await,
        Side::start(other, &plan, watched).await,
    ];
    let mut story = format!("seed {seed}, watched: {}: {body:#?}", watched.is_some());
    let mut page = None;
    let mut shown = [None, None];
    for (number, press) in presses.iter().enumerate() {
        if page.is_none() {
            let first = [sides[0].open(view).await, sides[1].open(view).await];
            same(&first[0], &first[1], &story);
            match &first[0] {
                ServerMessage::First(first) => {
                    seen.opened += 1;
                    page = Some(first.sub_id);
                }
                ServerMessage::Refusal(_) => seen.refused += 1,
                other => panic!("{other:?}"),
            }
            shown = [0, 1].map(|side| Shown::after(&first[side]));
        }
        let at = second().await;
        let number = number as u8 + 1;
        let [one, other] = &mut sides;
        let (one, other) = tokio::join!(
            one.press(&plan, number, press, press.n[0], at),
            other.press(&plan, number, press, press.n[1], at),
        );
        if now() as u64 / 1_000 != at as u64 / 1_000 {
            for side in sides {
                side.end().await;
            }
            return None;
        }
        let outcomes = [one, other];
        story += &format!(
            "\n{} {}({:?}, {:?}): {outcomes:?}",
            press.person, press.verb, press.text, press.n
        );
        seen.committed += u64::from(matches!(outcomes[0], Outcome::Committed { .. }));
        if press.person == BEN {
            assert_eq!(outcomes[0], outcomes[1], "{story}");
        }
        if let Some(open) = page {
            let received = [sides[0].received(open).await, sides[1].received(open).await];
            for (one, other) in received[0].iter().zip(&received[1]) {
                same(one, other, &story);
            }
            assert_eq!(received[0].len(), received[1].len(), "{story}");
            for (shown, received) in shown.iter_mut().zip(&received) {
                let shown = shown.as_mut().unwrap();
                for message in received {
                    if let ServerMessage::Frame(frame) = message {
                        let deltas = frame.deltas.iter().filter(|delta| delta.sub_id == open);
                        deltas.for_each(|delta| shown.change(&delta.delta));
                    }
                }
            }
            seen.changed += u64::from(received[0].len() > 1);
            if matches!(received[0].last(), Some(ServerMessage::Refusal(_))) {
                page = None;
            }
        }
    }
    let first = [sides[0].open(view).await, sides[1].open(view).await];
    same(&first[0], &first[1], &story);
    for ((side, first), shown) in sides.into_iter().zip(&first).zip(shown) {
        if page.is_some() {
            assert_eq!(shown, Shown::after(first), "kept open, {story}");
        }
        let before = side.opened(view).await;
        let side = Side::start(side.end().await, &plan, None).await;
        let after = side.opened(view).await;
        for (before, after) in before.iter().zip(&after) {
            same(before, after, &format!("restarted, {story}"));
        }
        side.end().await;
    }
    Some(seen)
}

#[tokio::test]
async fn a_page_is_the_same_whatever_its_reader_may_not_see() {
    let from = number("PAIRED_FROM", 112);
    let mut seen = Seen::default();
    let pages = number("PAIRED_PAGES", 4);
    for seed in from..from + pages {
        let case = loop {
            if let Some(case) = compare(seed).await {
                break case;
            }
        };
        seen.committed += case.committed;
        seen.opened += case.opened;
        seen.refused += case.refused;
        seen.changed += case.changed;
    }
    println!(
        "{pages} cases: {} presses committed, {} pages opened, {} refused, {} changes",
        seen.committed, seen.opened, seen.refused, seen.changed
    );
    if pages >= 4 {
        assert!(seen.committed > 0 && seen.opened > 0 && seen.changed > 0);
    }
}
