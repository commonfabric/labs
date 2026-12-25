//! Measures a chat by the number of pattern offers that it stores. The program
//! is for a comparison of two versions of the server and runs only when asked:
//! `CASE` is `plain`, `copies` or `distinct`, `PAIR` adds a second subscription
//! that every event changes, `SIZES` lists the numbers of offers, and
//! `CF_WORK_LOG` names the file for the store's own counts.

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::times,
    *,
};
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::{Argument, encode_arguments};
use commonfabric_core_protocol::describe::Type;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const TYPES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Team = {name:string};
type Shown = {title:string};
type Kind = PatternRef<{},Shown>;
type Form = PatternRef<{done:Verb<void>},Shown>;
type Offered = {name:string;copy:boolean;kind:Kind;form:Form};
"#;

const TEAM: &str = r#"
export const Page = pattern((s:PatternState<{name:string}>)=>({name:s.name,[UI]:<p>{s.name}</p>}));
"#;

/// Binds two of its teams at one place in the source, so 32 teams give 1,024
/// different offers.
const INSTALLER: &str = r#"
type State = {chat:InstanceRef<{install:Verb<Offered>}>;teams:Default<{team:InstanceRef<Team>}[],[]>};
type Pair = {home:InstanceRef<Team>;away:InstanceRef<Team>};
const Banner = pattern((s:PatternState<Pair>)=>({title:s.home.name,[UI]:<b>{s.home}</b>}));
const Reply = pattern((s:PatternState<Pair&{done:Verb<void>}>)=>({title:s.home.name,[UI]:<i>{s.away}</i>}));
const add = handler<{team:InstanceRef<Team>},State>(({team},s)=>{s.teams.push({team});});
const install = handler<{name:string;copy:boolean;home:number;from:number;to:number},State>(({name,copy,home,from,to},s)=>{
    const h = s.teams[home];
    if (h===undefined) throw new Error("Missing team.");
    for (let i = from; i < to; i++) {
        const a = s.teams[copy ? 0 : i];
        if (a===undefined) throw new Error("Missing team.");
        s.chat.install({name, copy, kind:Banner.bind({home:h.team,away:a.team}), form:Reply.bind({home:h.team,away:a.team})});
    }
});
export const Page = pattern((s:PatternState<State>)=>({add:add(s),install:install(s)}));
"#;

/// Offers the same two patterns without a bound team.
const PLAIN: &str = r#"
type State = {chat:InstanceRef<{install:Verb<Offered>}>;teams:Default<{team:InstanceRef<Team>}[],[]>};
const Banner = pattern((_:PatternState<{}>)=>({title:"T0",[UI]:<b>T0</b>}));
const Reply = pattern((_:PatternState<{done:Verb<void>}>)=>({title:"T0",[UI]:<i>T0</i>}));
const add = handler<{team:InstanceRef<Team>},State>(({team},s)=>{s.teams.push({team});});
const install = handler<{name:string;copy:boolean;home:number;from:number;to:number},State>(({name,copy,from,to},s)=>{
    for (let i = from; i < to; i++) s.chat.install({name, copy, kind:Banner.bind({}), form:Reply.bind({})});
});
export const Page = pattern((s:PatternState<State>)=>({add:add(s),install:install(s)}));
"#;

const CHAT: &str = r#"
interface Entry {name:string;kind:Kind;form:Form;used:Default<number,0>}
type State = {entries:Default<Entry[],[]>;opened:Default<{label:string;entry:Entry;use?:InstanceRef<Shown>}[],[]>};
const install = handler<Offered,State>(({name,copy,kind,form},s)=>{
    if (copy || !s.entries.some(e=>e.kind===kind)) s.entries.push({name,kind,form});
});
const done = handler<void,{entry:Entry}>((_,{entry})=>{entry.used = entry.used+1;});
const rename = handler<{from:string;to:string},State>(({from,to},s)=>{
    const entry = s.entries.find(e=>e.name===from);
    if (entry===undefined) throw new Error("Missing offer.");
    entry.name = to;
});
const drop = handler<{name:string},State>(({name},s)=>{
    const entry = s.entries.find(e=>e.name===name);
    if (entry===undefined) throw new Error("Missing offer.");
    s.entries.remove(entry);
});
const open = handler<{name:string;label:string},State>(({name,label},s)=>{
    const entry = s.entries.find(e=>e.name===name);
    if (entry===undefined) throw new Error("Missing offer.");
    s.opened.push({label,entry});
    const row = s.opened.at(-1);
    if (row===undefined) throw new Error("Missing row.");
    row.use = entry.form({done:done({entry})});
});
export const Page = pattern((s:PatternState<State>)=>({
    install:install(s), rename:rename(s), drop:drop(s), open:open(s),
    names:s.entries.map(e=>({name:e.name,opened:s.opened.length})),
    [UI]:<div><ul>{s.entries.map(e=><li>{e.name}<e.kind/></li>)}</ul><ol>{s.opened.map(o=><li>{o.label}</li>)}</ol></div>
}));
"#;

const TEAMS: usize = 32;
const SAMPLES: usize = 7;

/// An exported verb, as `Describe` gives it.
struct Verb {
    target: Space,
    id: u32,
    plan: [u8; 32],
    fields: BTreeMap<String, u32>,
}

/// What one request took.
#[derive(Default)]
struct Cost {
    time: Vec<Duration>,
    bytes: Vec<usize>,
    rows: Vec<u64>,
}

impl Cost {
    fn add(&mut self, (time, bytes): (Duration, usize), rows: u64) {
        self.time.push(time);
        self.bytes.push(bytes);
        self.rows.push(rows);
    }

    /// Prints the middle and the largest value of each figure.
    fn print(mut self, what: &str) {
        self.time.sort();
        self.bytes.sort();
        self.rows.sort();
        let ms = |time: Duration| time.as_secs_f64() * 1e3;
        let (middle, last) = (self.time.len() / 2, self.time.len() - 1);
        println!(
            "COST {what} | {:.1} {:.1} ms | {} {} rows read | {} {} bytes",
            ms(self.time[middle]),
            ms(self.time[last]),
            self.rows[middle],
            self.rows[last],
            self.bytes[middle],
            self.bytes[last],
        );
    }
}

/// Counts the rows that the store read since the last call.
struct Work {
    path: std::path::PathBuf,
    lines: usize,
}

impl Work {
    async fn take(&mut self) -> u64 {
        // The server writes its line after the answer.
        tokio::time::sleep(Duration::from_millis(30)).await;
        let log = fs::read_to_string(&self.path).unwrap_or_default();
        let lines: Vec<_> = log.lines().collect();
        let new = &lines[self.lines..];
        self.lines = lines.len();
        new.iter()
            .map(|line| {
                let work: serde_json::Value = serde_json::from_str(line).unwrap();
                let rows = |work: &serde_json::Value| work["rows_read"].as_u64().unwrap();
                rows(&work) + rows(&work["writer"])
            })
            .sum()
    }
}

/// The person who works with the chat.
struct Person {
    socket: Socket,
    events: u64,
}

impl Person {
    async fn verb(&mut self, target: Space, name: &str) -> Verb {
        let describe = Describe {
            request_id: 1,
            space: target.0,
            instance: target.1,
        };
        let reply = exchange(&mut self.socket, describe.encode().unwrap()).await;
        let described = Described::decode(&reply).unwrap();
        let verb = described.exports.iter().find(|e| e.name == name).unwrap();
        let Some(Type::Record(fields)) = &verb.event else {
            panic!("{verb:?}")
        };
        Verb {
            target,
            id: verb.id,
            plan: described.plan_hash.0,
            fields: fields.iter().map(|f| (f.name.clone(), f.id)).collect(),
        }
    }

    /// Sends an event that the server accepts. Returns when it was sent, and the
    /// time until the answer and its size.
    async fn send(
        &mut self,
        verb: &Verb,
        arguments: Vec<(&str, Argument)>,
    ) -> (Instant, (Duration, usize)) {
        let sent = self.try_send(verb, arguments).await;
        sent.unwrap_or_else(|frame| panic!("{frame:?}"))
    }

    async fn try_send(
        &mut self,
        verb: &Verb,
        arguments: Vec<(&str, Argument)>,
    ) -> Result<(Instant, (Duration, usize)), Box<FrameMessage>> {
        self.events += 1;
        let arguments = arguments
            .into_iter()
            .map(|(name, value)| (verb.fields[name], value))
            .collect();
        let arguments = encode_arguments(&arguments).unwrap();
        let mut message = event(verb.target, 0, SpaceVerbId::Leave, arguments, None);
        message.handler = verb.id;
        message.plan = Some(verb.plan);
        message.client_event_id[..8].copy_from_slice(&self.events.to_le_bytes());
        let bytes = ClientMessage::Event(message).encode().unwrap();
        loop {
            let start = Instant::now();
            let reply = exchange(&mut self.socket, bytes.clone()).await;
            let time = start.elapsed();
            let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
            match &frame.outcomes[0].kind {
                Outcome::Busy { retry_after_ms } => {
                    let time = Duration::from_millis((*retry_after_ms).into());
                    tokio::time::sleep(time).await;
                }
                Outcome::Committed { .. } => return Ok((start, (time, reply.len()))),
                _ => return Err(Box::new(frame)),
            }
        }
    }
}

fn text(s: &str) -> Argument {
    Argument::Text(s.into())
}

fn number(n: usize) -> Argument {
    Argument::Number(Number::new(n as f64))
}

/// Opens the page of the chat. Returns the connection, the time and size of the
/// first message, and the message.
async fn page(url: &str, app: Space, view: u32) -> (Socket, (Duration, usize), Vec<u8>) {
    // A browser lets the server name a part that it already has.
    let understands = vec!["base".into(), "mount-reuse".into()];
    let browser = socket::browser();
    let (mut tab, _) = socket::open_with_features(url.into(), 1, browser, None, understands).await;
    let (cost, first) = subscribe(&mut tab, app, view, 1).await;
    (tab, cost, first)
}

/// Subscribes to a view and waits for its first message.
async fn subscribe(
    tab: &mut Socket,
    app: Space,
    view: u32,
    sub: u32,
) -> ((Duration, usize), Vec<u8>) {
    let ClientMessage::Subscribe(mut request) =
        ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap()
    else {
        panic!()
    };
    request.window.count = 2048;
    request.sub_id = sub;
    let request = ClientMessage::Subscribe(request).encode().unwrap();
    loop {
        let start = Instant::now();
        let reply = exchange(tab, request.clone()).await;
        let time = start.elapsed();
        match ServerMessage::decode(&reply).unwrap() {
            ServerMessage::First(_) => return ((time, reply.len()), reply),
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { retry_after_ms },
                ..
            }) => tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await,
            other => panic!("{other:?}"),
        }
    }
}

/// Waits for the message that brings a text to an open page. Returns the time
/// since the event was sent, and the size of all messages up to that one.
async fn update(tab: &mut Socket, start: Instant, text: &str) -> (Duration, usize) {
    let mut bytes = 0;
    loop {
        let message = timeout(Duration::from_secs(60), tab.next()).await;
        let message = message.expect(text).unwrap().unwrap();
        if let Message::Binary(message) = message {
            bytes += message.len();
            if times(&message, text) > 0 {
                return (start.elapsed(), bytes);
            }
        }
    }
}

/// Reads what the open page still gets for earlier events.
async fn settle(tab: &mut Socket) {
    while let Ok(message) = timeout(Duration::from_millis(100), tab.next()).await {
        message.unwrap().unwrap();
    }
}

#[tokio::test]
#[ignore = "a measurement, which needs CASE, SIZES and CF_WORK_LOG"]
async fn offer_costs() {
    let set = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("Set {name}."));
    let case = set("CASE");
    let pair = std::env::var_os("PAIR").is_some();
    let copies = match case.as_str() {
        "plain" | "copies" => true,
        "distinct" => false,
        _ => panic!("{case}"),
    };
    let sizes: Vec<usize> = set("SIZES")
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    let mut work = Work {
        path: set("CF_WORK_LOG").into(),
        lines: 0,
    };
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let url = format!("ws://{}/ws", server.addr);
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let source = |text: &str| format!("{TYPES}{text}");
    let installs = if case == "plain" { PLAIN } else { INSTALLER };
    let team = pattern(&mut owner, space, &source(TEAM), 1).await;
    let installer = pattern(&mut owner, space, &source(installs), 2).await;
    let lock = pattern(&mut owner, space, &source(CHAT), 3).await;
    let chat = instance(&mut owner, space, &lock, 4, &[]).await;
    let bindings = [("chat", Value::Ref(chat.1))];
    let installer = instance(&mut owner, space, &installer, 5, &bindings).await;
    let mut teams = vec![];
    for n in 0..TEAMS {
        let name = [("name", Value::text(&format!("T{n}").as_str().into()))];
        teams.push(instance(&mut owner, space, &team, 10 + n as u8, &name).await);
    }
    let mut person = Person {
        socket: owner,
        events: 0,
    };
    let add = person.verb(installer, "add").await;
    for team in teams {
        let team = vec![("team", Argument::Handle(team.1))];
        person.send(&add, team).await;
    }
    let install = person.verb(installer, "install").await;
    let rename = person.verb(chat, "rename").await;
    let drop = person.verb(chat, "drop").await;
    let open = person.verb(chat, "open").await;
    let view = lock.views.active["entry#Page.[UI]"];
    let offer = |name: &str, first: usize, count: usize| {
        vec![
            ("name", text(name)),
            ("copy", Argument::Bool(copies)),
            ("home", number(if copies { 0 } else { first / TEAMS })),
            ("from", number(first % TEAMS)),
            ("to", number(first % TEAMS + count)),
        ]
    };
    let mut stored = 0;
    // One event brings many offers if the server accepts that.
    let mut most = TEAMS;
    let mut current = String::from("first");
    for size in sizes {
        while stored < size {
            let name = if stored == 0 { "first" } else { "offer" };
            let room = if stored == 0 {
                1
            } else {
                TEAMS - stored % TEAMS
            };
            let count = room.min(size - stored).min(most);
            let sent = person.try_send(&install, offer(name, stored, count)).await;
            if let Err(frame) = sent {
                assert!(count > 1, "{frame:?}");
                most = 1;
                continue;
            }
            stored += count;
        }
        let (mut tab, _, first) = page(&url, chat, view).await;
        if pair {
            let names = lock.views.active["entry#Page.names"];
            subscribe(&mut tab, chat, names, 2).await;
        }
        let also = if pair { " pair" } else { "" };
        let what = |step: &str| format!("{case}{also} {size} {step}");
        println!(
            "COST {} | {} offers named, team shown {} times",
            what("page has"),
            times(&first, "offer") + times(&first, &current),
            times(&first, "T0"),
        );
        work.take().await;
        let mut pages = Cost::default();
        for _ in 0..SAMPLES {
            let (_tab, cost, _) = page(&url, chat, view).await;
            pages.add(cost, work.take().await);
        }
        pages.print(&what("first page"));
        let steps = ["change", "add", "create"];
        let mut costs = steps.map(|_| [Cost::default(), Cost::default()]);
        for n in 0..SAMPLES {
            let next = format!("name {size} {n}");
            let added = format!("added {size} {n}");
            let label = format!("label {size} {n}");
            let change = vec![("from", text(&current)), ("to", text(&next))];
            let create = vec![("name", text(&next)), ("label", text(&label))];
            let events = [
                (&rename, change, &next),
                (&install, offer(&added, size, 1), &added),
                (&open, create, &label),
            ];
            for ((verb, arguments, text), costs) in events.into_iter().zip(&mut costs) {
                settle(&mut tab).await;
                let (start, event) = person.send(verb, arguments).await;
                let update = update(&mut tab, start, text).await;
                let rows = work.take().await;
                costs[0].add(event, rows);
                costs[1].add(update, rows);
            }
            current = next;
            // Each round starts with the same number of offers.
            person.send(&drop, vec![("name", text(&added))]).await;
            work.take().await;
        }
        for (step, [event, update]) in steps.into_iter().zip(costs) {
            event.print(&what(&format!("{step}, event")));
            update.print(&what(&format!("{step}, open page")));
        }
    }
    std::mem::drop(person);
    server.stop().await;
}
