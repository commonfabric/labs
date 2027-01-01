//! Pages whose view needs more than one evaluation may use (READ-20).

use super::{
    instance_bindings::{
        database, designate, instance, open_view, pattern, root_instance, save_with, space_for_root,
    },
    part_lookups::call,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;
use std::time::{Duration, Instant};

/// The view makes a text whose length is a stored number. `NOTES` can add a
/// private list, whose readers alone may know that it is empty.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Note = {text:string};
type State = {size:Default<number,3>; notes:NOTES};
const resize = handler<{size:number},Pick<State,"size">>(({size},s)=>{s.size=size;});
const keep = handler<{text:TEXT},Pick<State,"notes">>(({text},s)=>{s.notes.push({text});});
export const Page = pattern((s:PatternState<State>)=>({
    resize:resize(s), keep:keep(s),
    [UI]: <main><h1>{`size ${"x".repeat(s.size).length}`}</h1><p>{s.notes.length}</p></main>
}));
"#;

/// The types of a list that only person 1 may read, and of a text for it.
const PRIVATE: (&str, &str) = (
    "Confidential<Default<Note[],[]>,Owner>",
    "Confidential<string,Owner>",
);

/// The type of a list that everyone may read except for the texts in it, and
/// the type of the text in an event. An event with a private text could not add
/// to a list that everyone sees, so only the stored text is private.
const PRIVATE_TEXTS: (&str, &str) = ("Default<{text:Confidential<string,Owner>}[],[]>", "string");

fn size(size: f64) -> Vec<(&'static str, Argument)> {
    vec![("size", Argument::Number(Number::new(size)))]
}

async fn answer(server: &Server, viewer: u8, app: Space, lock: &PlanLock) -> ServerMessage {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut tab, subscription(app.0, app.1, view)).await
}

/// The source of the page with a list of the type `notes`.
fn page(notes: &str, text: &str) -> String {
    let source = PAGE.replace("NOTES", notes).replace("TEXT", text);
    source.replace("OWNER", &did(&id(1)))
}

/// The root of a space and another instance of the same source. Person 1 owns
/// the space, and person 2 reads it.
async fn pages(owner: &mut Socket, source: &str) -> [(Space, PlanLock); 2] {
    let space = space_for_root(owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(owner, space, 10, grant).await;
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let root_lock = save_with(owner, space, source, 1, lock).await;
    let root = instance(owner, space, &root_lock, 2, &[]).await;
    designate(owner, root).await;
    let lock = pattern(owner, space, source, 3).await;
    let other = instance(owner, space, &lock, 4, &[]).await;
    [(root, root_lock), (other, lock)]
}

/// The first visit names the limit, for the root of a space and for any other
/// instance.
#[tokio::test]
async fn a_page_that_needs_too_much_names_the_limit_that_it_reached() {
    names_the_limit("Default<Note[],[]>", "string", true).await;
}

/// Which limit a view reached can depend on data that the reader may not see.
#[tokio::test]
async fn a_limit_is_not_named_to_a_reader_of_a_page_with_private_data() {
    names_the_limit(PRIVATE.0, PRIVATE.1, false).await;
}

/// The owner is always told the limit, and the other reader if `named`.
async fn names_the_limit(notes: &str, text: &str, named: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let source = page(notes, text);
    let pages = pages(&mut owner, &source).await;
    for (n, (app, lock)) in pages.iter().enumerate() {
        let app = *app;
        let nonce = 50 + 10 * n as u8;
        call(&mut owner, app, "resize", nonce, size(2e7)).await;
        for step in ["empty", "one note"] {
            if step == "one note" {
                let text = vec![("text", Argument::Text("a note".into()))];
                call(&mut owner, app, "keep", nonce + 1, text).await;
            }
            for (viewer, named) in [(1, true), (2, named)] {
                let reply = answer(&server, viewer, app, lock).await;
                let ServerMessage::Refusal(refusal) = reply else {
                    panic!("{step} {viewer} {reply:?}")
                };
                if named {
                    let Refusal::Limit { limit, .. } = refusal.reason else {
                        panic!("{step} {viewer} {refusal:?}")
                    };
                    assert!(
                        matches!(limit, call::Limit::ValueBytes | call::Limit::Fuel),
                        "{limit:?}"
                    );
                } else {
                    assert_eq!(refusal.reason, Refusal::Refused, "{step} {viewer}");
                }
            }
        }
        call(&mut owner, app, "resize", nonce + 2, size(3.0)).await;
        let reply = answer(&server, 1, app, lock).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
    server.stop().await;
}

/// The page shows the first rows of a private list by an index. `WISH` can add
/// a wish, with which the server never puts off the lists of a view.
const FIRST_NOTES: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type Confidential,type Wish} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Note = {size:number};
type State = {notes:Confidential<Default<Note[],[]>,Owner>;WISH};
const keep = handler<{size:Confidential<number,Owner>},Pick<State,"notes">>(({size},s)=>{s.notes.push({size});});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s),
    [UI]: <main>SHOWN{s.notes.toSorted((a,b)=>b.size-a.size).slice(0,2).map((note)=><p>{`size ${"x".repeat(note.size).length}`}</p>)}</main>
}));
"#;

/// A server that has not loaded a list since its start can read the first rows
/// from the index and leave the list out. If that read stops at a limit, the
/// server repeats it with the whole list, and the answer must then count the
/// private rows. A page with a wish loads the list from the start.
#[tokio::test]
async fn a_limit_is_not_named_when_a_row_from_an_index_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let mut pages = vec![];
    for (wish, shown) in [
        ("", ""),
        (
            r#"name?:Wish<string,"space","name">"#,
            "<b>{s.name ?? \"none\"}</b>",
        ),
    ] {
        let n = 20 + 3 * pages.len() as u8;
        let source = FIRST_NOTES
            .replace("OWNER", &did(&id(1)))
            .replace("WISH", wish)
            .replace("SHOWN", shown);
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call(&mut owner, app, "keep", n + 2, size(2e7)).await;
        pages.push((app, lock));
    }
    drop(owner);
    let mut answers = vec![];
    for started in ["running", "restarted"] {
        for (page, (app, lock)) in pages.iter().enumerate() {
            for viewer in [2, 1] {
                if started == "restarted" {
                    server.stop().await;
                    server = Server::start(dir.path(), 99).await;
                }
                let reply = answer(&server, viewer, *app, lock).await;
                let named = matches!(&reply, ServerMessage::Refusal(refusal)
                    if matches!(refusal.reason, Refusal::Limit { .. }));
                answers.push((started, page, viewer, named));
            }
        }
    }
    server.stop().await;
    let expected: Vec<_> = ["running", "restarted"]
        .into_iter()
        .flat_map(|started| [0, 1].map(|page| (started, page)))
        .flat_map(|(started, page)| [2, 1].map(|viewer| (started, page, viewer, viewer == 1)))
        .collect();
    assert_eq!(answers, expected);
}

/// One browser session with views of `pages`.
struct Tab<'a> {
    socket: Socket,
    pages: &'a [(Space, PlanLock); 2],
}

impl Tab<'_> {
    /// Subscribes to a page, and returns the next message about a view. A
    /// message that the server sent before its answer is returned instead.
    async fn open(&mut self, page: usize, sub_id: u32, request_id: u32) -> ServerMessage {
        let ((space, instance), lock) = &self.pages[page];
        let view = lock.views.active["entry#Page.[UI]"];
        let request = ClientMessage::decode(&subscription(*space, *instance, view)).unwrap();
        let ClientMessage::Subscribe(mut request) = request else {
            panic!("{request:?}")
        };
        (request.sub_id, request.request_id) = (sub_id, request_id);
        self.send(ClientMessage::Subscribe(request)).await;
        self.reply().await
    }

    async fn send(&mut self, message: ClientMessage) {
        let bytes = message.encode().unwrap();
        self.socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
    }

    async fn receive(&mut self) -> ServerMessage {
        let message = socket::receive(&mut self.socket);
        let limit = Duration::from_secs(30);
        tokio::time::timeout(limit, message)
            .await
            .expect("a message")
    }

    /// The next message that is no change of an open view.
    async fn reply(&mut self) -> ServerMessage {
        loop {
            let message = self.receive().await;
            if !matches!(message, ServerMessage::Frame(_)) {
                return message;
            }
        }
    }

    /// Asks for a page as `open` does, and again whenever the server says that
    /// it is too soon. Also returns the time of the last request.
    async fn wait_and_open(
        &mut self,
        page: usize,
        sub_id: u32,
        request_id: u32,
    ) -> (Instant, ServerMessage) {
        loop {
            let asked = Instant::now();
            let message = self.open(page, sub_id, request_id).await;
            if !is_busy(&message) {
                return (asked, message);
            }
            Tab::asks(message, sub_id, request_id).await;
        }
    }

    /// The message asks the browser to subscribe again. Returns after the time
    /// that it names.
    async fn asks(message: ServerMessage, sub_id: u32, request_id: u32) {
        let ServerMessage::Refusal(refusal) = message else {
            panic!("{message:?}")
        };
        assert_eq!((refusal.sub_id, refusal.request_id), (sub_id, request_id));
        let Refusal::Busy { retry_after_ms } = refusal.reason else {
            panic!("{refusal:?}")
        };
        assert!(retry_after_ms <= 60_000, "{retry_after_ms}");
        tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
    }
}

fn is_busy(message: &ServerMessage) -> bool {
    matches!(message, ServerMessage::Refusal(r) if matches!(r.reason, Refusal::Busy { .. }))
}

#[track_caller]
fn limited(message: ServerMessage) {
    let ServerMessage::Refusal(refusal) = message else {
        panic!("{message:?}")
    };
    assert!(
        matches!(refusal.reason, Refusal::Limit { .. }),
        "{refusal:?}"
    );
}

/// The refusal that names no limit.
#[track_caller]
fn refused(message: ServerMessage, sub_id: u32) {
    let ServerMessage::Refusal(refusal) = message else {
        panic!("{message:?}")
    };
    assert_eq!((refusal.sub_id, refusal.reason), (sub_id, Refusal::Refused));
}

#[track_caller]
fn opened(message: ServerMessage, sub_id: u32) {
    let ServerMessage::First(first) = message else {
        panic!("{message:?}")
    };
    assert_eq!(first.sub_id, sub_id);
}

/// A page that reaches a limit ends alone. The browser is asked to subscribe
/// again when a row changes that its viewer may read, and only then.
#[tokio::test]
async fn an_open_page_opens_again_when_its_data_is_within_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let source = page(PRIVATE_TEXTS.0, PRIVATE_TEXTS.1);
    let pages = pages(&mut owner, &source).await;
    let [(page, _), (other, _)] = pages;
    let mut tabs = vec![];
    for viewer in [1, 2] {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        let mut tab = Tab {
            socket,
            pages: &pages,
        };
        opened(tab.open(0, 1, 11).await, 1);
        opened(tab.open(1, 2, 12).await, 2);
        tabs.push(tab);
    }
    let [first, second] = &mut tabs[..] else {
        unreachable!()
    };

    call(&mut owner, page, "resize", 50, size(2e7)).await;
    for tab in [&mut *first, &mut *second] {
        Tab::asks(tab.reply().await, 1, 11).await;
        limited(tab.open(0, 1, 13).await);
    }

    // Only the owner may read the new row. Another subscribe
    // shows that nothing was sent to the other person before its answer.
    let text = vec![("text", Argument::Text("private".into()))];
    call(&mut owner, page, "keep", 51, text).await;
    Tab::asks(first.reply().await, 1, 13).await;
    opened(second.open(1, 3, 14).await, 3);
    limited(first.open(0, 1, 15).await);

    // The other view of each session has stayed open.
    call(&mut owner, other, "resize", 52, size(4.0)).await;
    for tab in [&mut *first, &mut *second] {
        let message = tab.receive().await;
        let ServerMessage::Frame(frame) = message else {
            panic!("{message:?}")
        };
        assert!(frame.deltas.iter().any(|d| d.sub_id == 2), "{frame:?}");
    }

    call(&mut owner, page, "resize", 53, size(3.0)).await;
    Tab::asks(first.reply().await, 1, 15).await;
    opened(first.open(0, 1, 16).await, 1);
    Tab::asks(second.reply().await, 1, 13).await;
    opened(second.open(0, 1, 16).await, 1);
    server.stop().await;
}

/// The server forgets a refused page that the browser no longer wants, and one
/// whose viewer is not told the limit.
#[tokio::test]
async fn a_refused_page_that_nobody_waits_for_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let source = page(PRIVATE.0, PRIVATE.1);
    let pages = pages(&mut owner, &source).await;
    let (page, _) = pages[0];
    let mut tabs = vec![];
    for viewer in [1, 2] {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        tabs.push(Tab {
            socket,
            pages: &pages,
        });
    }
    let text = vec![("text", Argument::Text("private".into()))];
    call(&mut owner, page, "keep", 50, text).await;
    call(&mut owner, page, "resize", 51, size(2e7)).await;
    limited(tabs[0].open(0, 1, 11).await);
    let end = UnsubscribeMessage { sub_id: 1 };
    tabs[0].send(ClientMessage::Unsubscribe(end)).await;
    // The other person may not know how long the list is.
    refused(tabs[1].open(0, 1, 11).await, 1);
    // An answer to the owner's session shows that it has unsubscribed.
    opened(tabs[0].open(1, 2, 12).await, 2);
    call(&mut owner, page, "resize", 52, size(3.0)).await;
    // Nobody is asked to subscribe before the answer to another request.
    opened(tabs[0].open(1, 3, 13).await, 3);
    refused(tabs[1].open(1, 3, 13).await, 3);
    server.stop().await;
}

/// The server itself keeps the time between two evaluations of a page that
/// reached a limit. A browser that asks sooner is told how long to wait, also
/// if it has unsubscribed and uses another number.
#[tokio::test]
async fn a_page_that_reached_a_limit_is_not_evaluated_before_its_time() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let pages = pages(&mut owner, &page(PRIVATE_TEXTS.0, PRIVATE_TEXTS.1)).await;
    let (app, _) = pages[0];
    call(&mut owner, app, "resize", 50, size(2e7)).await;
    let url = format!("ws://{}/ws", server.addr);
    let mut tab = Tab {
        socket: socket::authenticate_url(url, 1).await,
        pages: &pages,
    };
    // A busy reply proves the delay even if a slow machine took more than
    // a second to evaluate the first request.
    let mut request = 10;
    loop {
        request += 2;
        let (asked, first) = tab.wait_and_open(0, 1, request).await;
        limited(first);
        let end = UnsubscribeMessage { sub_id: 1 };
        tab.send(ClientMessage::Unsubscribe(end)).await;
        let early = tab.open(0, 2, request + 1).await;
        if is_busy(&early) || asked.elapsed() < Duration::from_secs(1) {
            Tab::asks(early, 2, request + 1).await;
            break;
        }
    }
    call(&mut owner, app, "resize", 51, size(3.0)).await;
    let (_, message) = tab.wait_and_open(0, 2, request + 2).await;
    opened(message, 2);
    server.stop().await;
}

/// The page shows the largest rows of a list by an index, and `drop` removes
/// those of one size. The queue serves the root of a space with it and
/// reads the index, because of the button.
const LARGEST: &str = r#"
import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
interface Note {size:number}
type State = {title:Default<string,"none">;notes:Default<Note[],[]>};
const keep = handler<{size:number},State>(({size},s)=>{s.notes.push({size});});
const drop = handler<{size:number},State>(({size},s)=>{
    for (const note of s.notes.filter((note)=>note.size===size)) s.notes.remove(note);
});
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="named";});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s), drop:drop(s),
    [UI]: <main><button onClick={rename(s)}>{s.title}</button>{s.notes.toSorted((a,b)=>b.size-a.size).slice(0,2).map((note)=><p>{`size ${"x".repeat(note.size).length}`}</p>)}</main>
}));
"#;

/// Fills the only collection with two rows in the space of a stopped server
/// with copies of one of them, up to `rows`.
fn copy_row(dir: &Path, space: [u8; 32], rows: usize) {
    let db = rusqlite::Connection::open(database(dir, space)).unwrap();
    let count = |table: &str| -> usize {
        let sql = format!("SELECT count(*) FROM {table}");
        db.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    let sql = "SELECT name FROM sqlite_schema s WHERE type='table' AND name GLOB 'r_*'
        AND EXISTS (SELECT 1 FROM pragma_table_info(s.name) WHERE name='occurrence')";
    let mut names = db.prepare(sql).unwrap();
    let names = names.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let mut tables = names.map(Result::unwrap).filter(|name| count(name) == 2);
    let (Some(table), None) = (tables.next(), tables.next()) else {
        panic!("one collection with two rows")
    };
    let sql = "SELECT group_concat(name) FROM pragma_table_info(?) WHERE name!='id'";
    let columns: String = db.query_row(sql, [&table], |row| row.get(0)).unwrap();
    db.execute_batch(&format!(
        "WITH RECURSIVE n(i) AS (VALUES(3) UNION ALL SELECT i+1 FROM n WHERE i<{rows})
         INSERT INTO {table} SELECT randomblob(32),{columns} FROM (SELECT * FROM {table} LIMIT 1), n"
    ))
    .unwrap();
    assert_eq!(count(&table), rows);
}

/// A page over a list that is too long to be loaded for a refused page alone.
/// An event that looks for a row loads the list, so the browser is asked to
/// subscribe again when the event removes the row.
#[tokio::test]
async fn a_page_over_a_long_list_opens_again_after_a_row_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let lock = save_with(&mut owner, space, LARGEST, 1, lock).await;
    let app = root_instance(&mut owner, space, &lock, 21).await;
    for n in [22, 23] {
        call(&mut owner, app, "keep", n, size(1.0)).await;
    }
    drop(owner);
    server.stop().await;
    copy_row(dir.path(), app.0, 10_001);
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    call(&mut owner, app, "keep", 24, size(2e7)).await;
    // A server that has started again has not loaded the list.
    drop(owner);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;

    let pages = [(app, lock.clone()), (app, lock)];
    let url = format!("ws://{}/ws", server.addr);
    let mut tab = Tab {
        socket: socket::authenticate_url(url, 1).await,
        pages: &pages,
    };
    limited(tab.open(0, 1, 11).await);
    call(&mut owner, app, "drop", 25, size(2e7)).await;
    Tab::asks(tab.reply().await, 1, 11).await;
    opened(tab.open(0, 1, 12).await, 1);
    server.stop().await;
}
