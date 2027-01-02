//! Pages of two servers whose stores differ only in what one person may not read.
//!
//! Both servers get the same presses. Only the first person's private numbers
//! differ. They decide how many private rows there are, what private fields hold
//! and which branch a handler takes. Each message to the second person's page must
//! be the same on both servers (LABEL-35, LABEL-41).
//!
//! At the end the second person looks up each row that one of the servers has by its
//! address. Somebody can send them the address of a row that they may not know of. The
//! answer is then the one for a row that does not exist (DATA-61). `plans` has rows with
//! public content, and only the list keeps them from the second person (LABEL-80).
//!
//! The comparison leaves out the space's position. It counts every commit, also
//! one that the reader may not know of, which LABEL-81 forbids.
//!
//! A handler that needs every row of a list may tell a reader that one is withheld,
//! and nothing more (LABEL-85). So the second person presses such a handler only
//! where both servers withhold a row.
//!
//! At the end of a case, each person's page must also show the same after a restart
//! of the server, which has then kept nothing from the presses. And a page that was
//! open during the presses must show the same as one that is opened after them.
//!
//! Then the owner saves a next version on both servers. It declares other readers,
//! limits or scopes for the same lists and fields, and has another page. If the
//! server accepts it, the whole comparison runs again with the rows that are there.
//! No version that the server accepts may show what private values did to older rows
//! (LIFE-12).
//!
//! `PAIRED_PAGES` is the number of generated pages, and `PAIRED_FROM` the first
//! seed. Use them for a longer run or to repeat one seed. The default includes
//! seed 113, where a list cannot be computed and has also left out a row. Only the
//! first of the two may show.
use super::*;
use commonfabric_core_abi::{Core, source::SaveResult};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process, lock::Edits,
};
use commonfabric_core_exec::Datum;
use commonfabric_core_ir::{
    identity::Id,
    plan::{RelationId, UnavailableReason, ViewId},
};
use commonfabric_core_kernel::Label;
use commonfabric_core_protocol::{
    administration::LockEdit,
    payload::{Changes, Edit, Field, read_edits},
    resolve::{Resolve, Resolved, ResolvedMessage},
    wire::Reader,
};
use commonfabric_core_server::protocol::{
    ClientMessage, FirstMessage, FrameMessage, ReadOptions, ServerMessage, SubscribeMessage,
    ViewWindow, WindowMessage,
};
use commonfabric_core_testgen::choices::Choices;
use futures_util::{SinkExt, StreamExt};
use std::{collections::BTreeMap, net::SocketAddr, time::Duration};
use tokio_tungstenite::tungstenite::Message;

/// The first person, whose private values differ, and the one who looks.
const ADA: u8 = 1;
const BEN: u8 = 2;

const PAGE: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler, hasError,
  listWithSkip, type MaxConfidentiality, pattern, type PatternState, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Ada = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "ADA" }];
interface Note { text: string; rank: number }
interface Task { title: string; rank: number; hint: HINT }
interface State {
  title: TITLE;
  names: NAMES;
  tasks: TASKS;
  notes: NOTES;
  drafts: DRAFTS;
  plans: PLANS;
  secret: SECRET;
  own: OWN;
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
const rename = handler<Words, State>(({ text }, s) => {
  s.title = text;
  s.plans.push({ text, rank: 1 });
});
const name = handler<Words, State>(({ text }, s) => { s.names = [...s.names, text]; });
const leak = handler<Press, State>(({ text, n }, s) => {
  for (const note of s.notes) if (note.rank > n) s.title = text;
});
const tell = handler<Press, State>(({ text, n }, s) => { if (n > 2) s.names = [...s.names, text]; });
const count = handler<Words, State>(({ text }, s) => {
  if (s.notes.length > 2) throw new Error("full");
  s.title = text;
});
const Card = pattern((s: PatternState<{ name: string; open: Default<boolean, false> }>) => ({
  [UI]: <section>{s.name}{s.open && <b>open</b>}</section>,
}));
export default pattern((s: PatternState<State>) => ({
  write: write(s), draft: draft(s), drop: drop(s), assign: assign(s), hint: hint(s), hide: hide(s),
  keep: keep(s), rename: rename(s), name: name(s), leak: leak(s), tell: tell(s), count: count(s),
  [UI]: <main>
    BODY
  </main>,
}));
"#;

/// The declarations of each field of the state. The first version has the first ones,
/// and a next version can have any other.
const DECLARED: [(&str, &[&str]); 9] = [
    (
        "HINT",
        &[
            "Confidential<string, Ada>",
            "string",
            "Confidential<string, Own>",
        ],
    ),
    (
        "TITLE",
        &[
            r#"Default<string, "List">"#,
            r#"Confidential<Default<string, "List">, Ada>"#,
            r#"PerUser<Default<string, "List">>"#,
        ],
    ),
    (
        "NAMES",
        &[
            "Default<string[], []>",
            "Confidential<Default<string[], []>, Ada>",
            "MaxConfidentiality<Default<string[], []>, readonly []>",
            "PerUser<Default<string[], []>>",
        ],
    ),
    (
        "TASKS",
        &[
            "AllowListingSkip<Default<Task[], []>>",
            "Default<Task[], []>",
            "AllowListingSkip<Confidential<Default<Task[], []>, Ada>>",
            "AllowListingSkip<MaxConfidentiality<Default<Task[], []>, Ada>>",
            "AllowListingSkip<MaxConfidentiality<Default<Task[], []>, readonly []>>",
        ],
    ),
    (
        "NOTES",
        &[
            "AllowListingSkip<Confidential<Default<Note[], []>, Own>>",
            "AllowListingSkip<Default<Note[], []>>",
            "AllowListingSkip<Confidential<Default<Note[], []>, Ada>>",
            "AllowListingSkip<Confidential<MaxConfidentiality<Default<Note[], []>, Own>, Own>>",
            "AllowListingSkip<MaxConfidentiality<Default<Note[], []>, readonly []>>",
        ],
    ),
    (
        "DRAFTS",
        &[
            "AllowListingSkip<Confidential<Default<Note[], []>, Ada>>",
            "AllowListingSkip<Default<Note[], []>>",
            "AllowListingSkip<Confidential<Default<Note[], []>, Own>>",
            "AllowListingSkip<MaxConfidentiality<Default<Note[], []>, Ada>>",
            "AllowListingSkip<MaxConfidentiality<Default<Note[], []>, readonly []>>",
        ],
    ),
    (
        "PLANS",
        &[
            "AllowListingSkip<MaxConfidentiality<Default<Note[], []>, Ada>>",
            "AllowListingSkip<Default<Note[], []>>",
            "AllowListingSkip<MaxConfidentiality<Default<Note[], []>, readonly []>>",
            "AllowListingSkip<Confidential<Default<Note[], []>, Ada>>",
        ],
    ),
    (
        "SECRET",
        &[
            "Confidential<Default<number, 0>, Ada>",
            "Default<number, 0>",
            "Confidential<Default<number, 0>, Own>",
            "PerUser<Confidential<Default<number, 0>, Own>>",
        ],
    ),
    (
        "OWN",
        &[
            r#"PerUser<Confidential<Default<string, "">, Own>>"#,
            r#"PerUser<Default<string, "">>"#,
            r#"Confidential<Default<string, "">, Own>"#,
            r#"Default<string, "">"#,
        ],
    ),
];

const VERBS: [&str; 12] = [
    "write", "draft", "drop", "assign", "hint", "hide", "keep", "rename", "name", "leak", "tell",
    "count",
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
    verb: usize,
    text: String,
    n: [i64; 2],
}

/// One server with the second person's open page, if it was not refused.
struct Side {
    addr: SocketAddr,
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
        // A server that closes an idle space skips some numbers of events when it opens
        // it again. The identifiers of new rows would then differ.
        let spaces = dir.path().join("spaces");
        std::fs::write(
            spaces.join("parking.json"),
            r#"{"idle_ms":3600000,"sweep_ms":1000}"#,
        )
        .unwrap();
        let (addr, stop, task) = installed::serve_with_policy(dir.path(), Default::default()).await;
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
        let verb = format!("entry#{}", VERBS[press.verb]);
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
        let words = ["assign", "rename", "name", "count"].contains(&VERBS[press.verb]);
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

    /// The identifiers of the rows in all lists of the space, each with its table.
    fn rows(&self) -> BTreeMap<[u8; 32], String> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let path = installed::path(self.dir.path(), 7);
        let db = rusqlite::Connection::open_with_flags(path, flags).unwrap();
        let lists = "SELECT m.name FROM sqlite_schema m WHERE m.type='table'
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='owner')
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='expiry')";
        let mut lists = db.prepare(lists).unwrap();
        let lists = lists.query_map([], |row| row.get::<_, String>(0)).unwrap();
        let mut rows = BTreeMap::new();
        for list in lists.map(Result::unwrap) {
            let mut ids = db.prepare(&format!("SELECT id FROM {list}")).unwrap();
            let ids = ids.query_map([], |row| row.get::<_, [u8; 32]>(0)).unwrap();
            rows.extend(ids.map(|id| (id.unwrap(), list.clone())));
        }
        rows
    }

    /// Where an address in the space leads for the person of this session.
    async fn resolve(&self, tab: &mut socket::Socket, place: &str) -> Resolved {
        let host = self.addr.to_string();
        let space = socket::key(7).did().to_string();
        let request = Resolve {
            request_id: 1,
            address: format!("cf://{host}/{space}{place}"),
        };
        let request = Message::Binary(request.encode().unwrap().into());
        tab.send(request).await.unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(60), tab.next());
        let reply = reply.await.expect("The server did not answer");
        let reply = reply.unwrap().unwrap().into_data();
        let mut found = ResolvedMessage::decode(&reply).unwrap().result;
        if let Resolved::Found { canonical, .. } = &mut found {
            *canonical = canonical.replace(&host, "host");
        }
        found
    }

    /// What the second person gets for the address of a row: where it leads, and the
    /// row itself.
    async fn look_up(&self, row: [u8; 32]) -> (Resolved, ServerMessage) {
        let mut tab = socket::authenticate(self.addr, 7, BEN).await;
        // A session can name only what it has the identifier of.
        let Resolved::Found { entity, .. } = self.resolve(&mut tab, "").await else {
            panic!("The space has no address");
        };
        let place = format!("/cfrow1:{}", socket::hex(&row));
        let found = self.resolve(&mut tab, &place).await;
        let count = 1u32.to_le_bytes();
        let length = 32u32.to_le_bytes();
        let request = SubscribeMessage {
            sub_id: 2,
            request_id: 2,
            space: installed::id(7).to_vec(),
            instance: entity.to_vec(),
            view: commonfabric_core_server::describe::ROW,
            parameters: [&count[..], &[5], &length, &row].concat(),
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let once = ReadOptions {
            once: true,
            ..Default::default()
        };
        let bytes = request.encode_read(&once).unwrap();
        tab.send(Message::Binary(bytes.into())).await.unwrap();
        (found, next(&mut tab).await)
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
/// `withheld` says whether the second person has a note withheld on both servers.
fn presses(choices: &mut Choices, count: usize, withheld: &mut bool) -> Vec<Press> {
    let texts = ["tea", "milk", "bad rice", "figs", "oats"];
    // In half of the cases the first person has no notes on the second server.
    let none = choices.chance(50);
    (0..count)
        .map(|_| {
            let person = if choices.chance(70) { ADA } else { BEN };
            let n = choices.below(5) as i64;
            let other = match person {
                ADA if none => 0,
                ADA => choices.below(5) as i64,
                _ => n,
            };
            // Notes are in most parts of a page, so many presses write some.
            let mut verb = if choices.chance(35) {
                0
            } else {
                choices.below(VERBS.len())
            };
            if person == ADA {
                *withheld |= VERBS[verb] == "write" && n.min(other) > 0;
            } else if match VERBS[verb] {
                "leak" | "count" => !*withheld,
                "drop" => true,
                _ => false,
            } {
                verb = VERBS.iter().position(|verb| *verb == "rename").unwrap();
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
    read: u64,
    plans: u64,
    hidden: u64,
    versions: u64,
    rejected: u64,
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

/// The number of presses with the first version, and with each next one. A server rejects
/// most of the next ones.
const PRESSES: [usize; 4] = [8, 4, 4, 4];

/// Up to three parts of a page.
fn body(choices: &mut Choices) -> Vec<&'static str> {
    let parts = if choices.chance(85) {
        PRIVATE_PARTS
    } else {
        PARTS.len()
    };
    let mut body: Vec<_> = (0..3).map(|_| PARTS[choices.below(parts)]).collect();
    // A page cannot have the same part twice.
    body.sort_unstable();
    body.dedup();
    body
}

/// The source of a version, from the number of each declaration.
fn source(declared: &[usize; DECLARED.len()], body: &[&str]) -> String {
    let mut source = PAGE.replace("BODY", &body.join("\n    "));
    for ((name, declarations), &number) in DECLARED.iter().zip(declared) {
        source = source.replace(name, declarations[number]);
    }
    source.replace("ADA", socket::key(ADA).did().as_ref())
}

/// Compiles the next version, unless the compiler refuses it. Retires each name that the
/// source no longer has.
fn compile_next(source: &str, lock: &PlanLock) -> Option<(CompiledPlan, Vec<LockEdit>)> {
    let mut edits = BTreeMap::<String, Edits>::new();
    loop {
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(lock.clone()),
            edits: edits.clone(),
            lock_mode: LockMode::Update,
            limits: Default::default(),
        };
        let errors = match compile_in_process(&request) {
            CompileResponse::Analyzed { executable, .. } => {
                let retired = edits.into_iter().flat_map(|(section, edits)| {
                    edits.retire.into_iter().map(move |name| LockEdit {
                        section: section.clone(),
                        name,
                        rename_to: None,
                    })
                });
                return executable.map(|plan| (*plan, retired.collect()));
            }
            CompileResponse::Rejected(errors) => errors,
        };
        let asks = errors[0]
            .message
            .strip_prefix("confirm renames or retirements in ");
        let (section, names) = asks.and_then(|asks| asks.split_once(" (missing "))?;
        let (names, _) = names.split_once(", added ").unwrap();
        let retired = edits.entry(section.into()).or_default();
        assert!(retired.retire.is_empty(), "{errors:?}");
        retired.retire = serde_json::from_str(names).unwrap();
    }
}

/// Gives the next event of both stores the same number, which decides the identifiers of
/// its rows. A server skips some numbers when it stops.
fn align(stores: [std::path::PathBuf; 2]) {
    let stores = stores.map(|path| rusqlite::Connection::open(path).unwrap());
    let bound = "SELECT v FROM meta WHERE k = 'ingress_bound'";
    let bounds = [0, 1].map(|n| stores[n].query_row(bound, [], |row| row.get::<_, [u8; 8]>(0)));
    let bounds = bounds.map(|bound| bound.map_or(0, u64::from_le_bytes));
    for store in stores {
        let next = bounds[0].max(bounds[1]).to_le_bytes();
        let set = "INSERT OR REPLACE INTO meta (k, v) VALUES ('ingress_bound', ?)";
        store.execute(set, [next]).unwrap();
    }
}

/// Two servers that run the same version, and what has happened on them.
struct Pair {
    sides: [Side; 2],
    plan: CompiledPlan,
    view: u32,
    declared: [usize; DECLARED.len()],
    revision: u64,
    story: String,
    pressed: u8,
    seen: Seen,
}

impl Pair {
    /// Sends the presses and compares what the second person gets. Returns whether
    /// every press happened within one second.
    async fn press(&mut self, presses: &[Press]) -> bool {
        let Self {
            sides,
            plan,
            view,
            story,
            pressed,
            seen,
            ..
        } = self;
        let view = *view;
        let mut page = None;
        let mut shown = [None, None];
        for press in presses {
            if page.is_none() {
                let first = [sides[0].open(view).await, sides[1].open(view).await];
                same(&first[0], &first[1], story);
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
            *pressed += 1;
            let [one, other] = &mut *sides;
            let (one, other) = tokio::join!(
                one.press(plan, *pressed, press, press.n[0], at),
                other.press(plan, *pressed, press, press.n[1], at),
            );
            if now() as u64 / 1_000 != at as u64 / 1_000 {
                return false;
            }
            let outcomes = [one, other];
            *story += &format!(
                "\n{} {}({:?}, {:?}): {outcomes:?}",
                press.person, VERBS[press.verb], press.text, press.n
            );
            seen.committed += u64::from(matches!(outcomes[0], Outcome::Committed { .. }));
            if press.person == BEN {
                assert_eq!(outcomes[0], outcomes[1], "{story}");
            }
            if let Some(open) = page {
                let received = [sides[0].received(open).await, sides[1].received(open).await];
                for (one, other) in received[0].iter().zip(&received[1]) {
                    same(one, other, story);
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
        same(&first[0], &first[1], story);
        if page.is_some() {
            for (shown, first) in shown.iter().zip(&first) {
                assert_eq!(*shown, Shown::after(first), "kept open, {story}");
            }
        }
        true
    }

    /// Looks up each row that one of the servers has.
    async fn look_up(&mut self) {
        let plans = DECLARED.iter().position(|(name, _)| *name == "PLANS");
        // The first declaration keeps the rows of `plans` from the second person.
        let limited = self.declared[plans.unwrap()] == 0;
        let mut rows = self.sides[0].rows();
        rows.extend(self.sides[1].rows());
        let plans = self.plan.updated_lock.relations.active["entry#default.plans"];
        let plans = format!("_{plans:08x}");
        for (row, list) in rows {
            let story = format!("{}\nthe address of {}", self.story, socket::hex(&row));
            let [one, other] = &self.sides;
            let (one, other) = tokio::join!(one.look_up(row), other.look_up(row));
            assert_eq!(one.0, other.0, "{story}");
            same(&one.1, &other.1, &story);
            // A row with a field that the person may not read is found, and not read.
            let found = matches!(one.0, Resolved::Found { .. });
            let read = matches!(one.1, ServerMessage::First(_));
            assert!(found || !read, "{story}");
            if limited && list.ends_with(&plans) {
                assert!(!found, "{story}");
                self.seen.plans += 1;
            }
            self.seen.read += u64::from(read);
            self.seen.hidden += u64::from(!found);
        }
    }

    /// Starts both servers again. Each person's page must show the same as before.
    async fn restart(mut self, watched: bool) -> Self {
        let mut stopped = vec![];
        for side in self.sides {
            let before = side.opened(self.view).await;
            stopped.push((before, side.end().await));
        }
        align([0, 1].map(|side| installed::path(stopped[side].1.path(), 7)));
        let mut sides = vec![];
        for (before, dir) in stopped {
            let side = Side::start(dir, &self.plan, watched.then_some(self.view)).await;
            let after = side.opened(self.view).await;
            for (before, after) in before.iter().zip(&after) {
                same(before, after, &format!("restarted, {}", self.story));
            }
            sides.push(side);
        }
        self.sides = sides.try_into().ok().unwrap();
        self
    }

    /// Saves a version on both servers that differs in one or two declarations and has
    /// another page. Returns whether they accept it.
    async fn change(&mut self, choices: &mut Choices) -> bool {
        let mut next = self.declared;
        for _ in 0..=choices.below(2) {
            let place = choices.below(DECLARED.len());
            let all = DECLARED[place].1.len();
            next[place] = (next[place] + 1 + choices.below(all - 1)) % all;
        }
        let parts = body(choices);
        let source = &source(&next, &parts);
        let lock = &self.plan.updated_lock;
        let Some((plan, edits)) = compile_next(source, lock) else {
            return false;
        };
        self.story += &format!("\nsaved with {parts:#?}");
        for (place, (name, all)) in DECLARED.iter().enumerate() {
            if next[place] != self.declared[place] {
                self.story += &format!("\n{name}: {}", all[next[place]]);
            }
        }
        let (space, revision) = (installed::id(7), self.revision);
        let [one, other] = &self.sides;
        let (one, other) = tokio::join!(
            socket::try_save_pattern(one.addr, space, lock, revision, source, edits.clone()),
            socket::try_save_pattern(other.addr, space, lock, revision, source, edits),
        );
        let accepted = [&one, &other].map(|r| matches!(r.1, SaveResult::Accepted { .. }));
        assert_eq!(
            accepted[0], accepted[1],
            "{}\n{one:?}\n{other:?}",
            self.story
        );
        if let SaveResult::Rejected { diagnostics } = &one.1 {
            self.story += &format!("\nrejected: {}", diagnostics[0].message);
        }
        if !accepted[0] {
            self.seen.rejected += 1;
            return false;
        }
        self.seen.versions += 1;
        self.view = plan.updated_lock.views.active["entry#default.[UI]"];
        self.plan = plan;
        self.declared = next;
        self.revision = one.0.unwrap();
        true
    }

    async fn end(self) -> Seen {
        for side in self.sides {
            side.end().await;
        }
        self.seen
    }
}

/// Compares one case. Returns `None` if a press crossed into the next second.
async fn compare(seed: u64) -> Option<Seen> {
    let mut choices = Choices::seeded(seed);
    let declared = [0; DECLARED.len()];
    let parts = body(&mut choices);
    let source = source(&declared, &parts);
    let plan = compile(&source);
    let view = plan.updated_lock.views.active["entry#default.[UI]"];
    let dirs = [(); 2].map(|_| tempfile::tempdir().unwrap());
    install_source(dirs[0].path(), &source, &plan);
    installed::writer(dirs[0].path(), 7, BEN);
    copy(dirs[0].path(), dirs[1].path());
    let [one, other] = dirs;
    // The first person may read all of it. What the server keeps for their page
    // must not reach the second person's.
    let watched = choices.chance(50);
    let open = watched.then_some(view);
    let mut pair = Pair {
        sides: [
            Side::start(one, &plan, open).await,
            Side::start(other, &plan, open).await,
        ],
        plan,
        view,
        declared,
        revision: 2,
        story: format!("seed {seed}, watched: {watched}: {parts:#?}"),
        pressed: 0,
        seen: Seen::default(),
    };
    let mut withheld = false;
    for count in PRESSES {
        // The first presses use the version that is installed.
        if pair.pressed > 0 {
            if !pair.change(&mut choices).await {
                continue;
            }
            pair = pair.restart(watched).await;
        }
        let presses = presses(&mut choices, count, &mut withheld);
        if !pair.press(&presses).await {
            pair.end().await;
            return None;
        }
        pair.look_up().await;
        pair = pair.restart(watched).await;
    }
    Some(pair.end().await)
}

#[tokio::test]
async fn a_page_is_the_same_whatever_its_reader_may_not_see() {
    let from = number("PAIRED_FROM", 112);
    let mut seen = Seen::default();
    let pages = number("PAIRED_PAGES", 2);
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
        seen.read += case.read;
        seen.plans += case.plans;
        seen.hidden += case.hidden;
        seen.versions += case.versions;
        seen.rejected += case.rejected;
    }
    println!(
        "{pages} cases: {} presses committed, {} pages opened, {} refused, {} changes, \
         {} rows read by address, {} not found, {} next versions accepted, {} rejected",
        seen.committed,
        seen.opened,
        seen.refused,
        seen.changed,
        seen.read,
        seen.hidden,
        seen.versions,
        seen.rejected
    );
    if pages > 1 {
        assert!(seen.committed > 0 && seen.opened > 0 && seen.changed > 0);
        assert!(seen.read > 0 && seen.hidden > 0 && seen.plans > 0);
        assert!(seen.versions > 0 && seen.rejected > 0);
    }
}
