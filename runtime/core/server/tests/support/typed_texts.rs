//! Addresses that a person types into a control of a page (LABEL-109). The
//! server keeps the mark that a person entered them, whatever limits the field
//! has that a handler stores them in.

use super::{part_lookups::call, *};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::Datum;
use commonfabric_core_ir::plan::{HandlerId, PlanHash};
use commonfabric_core_protocol::argument::Argument;

/// Everybody may read what this page stores.
const PAGE: &str = r#"
import {handler,pattern,UI,type AuthoredByCurrentUser,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {
    signed: Default<{url:AuthoredByCurrentUser<string>}[],[]>;
    noted: Default<{url?:string}[],[]>;
};
const sign = handler<{value:string},State>((e,s)=>{
    const url = e.value.trim();
    if (url !== "") s.signed.push({url});
});
const note = handler<{value:string},State>((e,s)=>{ s.noted.push({url:e.value}); });
export const Page = pattern((s:PatternState<State>)=>({
    note: note(s),
    [UI]:<div>
        <input onInput={sign(s)}/><input onInput={note(s)}/>
        {s.signed.map((i)=><a href={i.url}>{i.url}</a>)}
        {s.noted.map((i)=>i.url===undefined ? <i>None</i> : <a href={i.url}>{i.url}</a>)}
    </div>
}));
"#;

/// Two persons may read the list. The handler reads it before it stores a text,
/// so the text gets the label of these readers. The space has no class for that
/// label and the mark before somebody types an address.
const PRIVATE: &str = r#"
import {handler,pattern,UI,type AnyOf,type Confidential,type Default,type PatternState} from "@commonfabric/pattern-language";
type User<S> = {type:"https://commonfabric.org/cfc/atom/User"; subject:S};
type Reader = readonly [AnyOf<readonly [User<"FIRST">,User<"SECOND">]>];
type State = {kept: Confidential<Default<{url:string}[],[]>, Reader>};
const keep = handler<{value:string},State>((e,s)=>{
    const url = e.value.trim();
    if (url !== "" && s.kept.length < 10) s.kept.push({url});
});
export const Page = pattern((s:PatternState<State>)=>({
    keep: keep(s),
    [UI]:<div><input onInput={keep(s)}/>{s.kept.map((i)=><a href={i.url}>{i.url}</a>)}</div>
}));
"#;

/// A page of one instance, open in the browser of a person.
struct Open<'a> {
    server: &'a Server,
    lock: &'a PlanLock,
    plan: PlanHash,
    app: Space,
    view: u32,

    /// How often the page has each address as a text.
    texts: usize,
}

impl<'a> Open<'a> {
    /// Opens the one instance that `frame` created.
    async fn new(
        server: &'a Server,
        (frame, lock, target): &'a (FrameMessage, PlanLock, Space),
        view: &str,
    ) -> Self {
        let Value::Bytes(instance) = result(frame) else {
            panic!("{frame:?}")
        };
        let app = (target.0, instance.as_slice().try_into().unwrap());
        let mut caller = server.connect(1).await;
        let request = Describe {
            space: app.0,
            instance: app.1,
            request_id: 10,
        };
        let reply = exchange(&mut caller, request.encode().unwrap()).await;
        Self {
            server,
            lock,
            plan: Described::decode(&reply).unwrap().plan_hash,
            app,
            view: lock.views.active[view],
            texts: 1,
        }
    }

    /// A session of a browser that shows no page yet.
    async fn browser(&self, person: u8) -> Socket {
        socket::authenticate_url(format!("ws://{}/ws", self.server.addr), person).await
    }

    async fn show(&self, person: u8) -> (Socket, FirstMessage) {
        let socket = self.browser(person).await;
        let (space, instance) = (self.app.0.to_vec(), self.app.1.to_vec());
        socket::subscription(socket, space, instance, false, self.view).await
    }

    async fn show_on(&self, person: u8, branch: Option<u64>) -> (Socket, FirstMessage) {
        let mut socket = self.browser(person).await;
        let bytes = subscription(self.app.0, self.app.1, self.view);
        let shown = ClientMessage::decode(&bytes).unwrap();
        Self::submit(&mut socket, shown, branch).await;
        match socket::receive(&mut socket).await {
            ServerMessage::First(first) => (socket, first),
            other => panic!("{other:?}"),
        }
    }

    /// The event of typing `text` into the control that handler `number`
    /// listens to.
    fn typed(&self, page: &Socket, number: u32, text: &str, n: u8) -> ClientMessage {
        use commonfabric_core_exec::Value as V;
        let public = commonfabric_core_kernel::LabelDictionary::new().public();
        let mut input = socket::browser_event(page, 10, self.plan, &[n; 32]);
        input.instance = self.app.1.to_vec();
        input.handler = HandlerId(number);
        input.arguments = [(0, Datum::new(V::Text(text.into()), public))].into();
        let bytes = commonfabric_core_abi::Core::encode_event(&input).unwrap();
        let ClientMessage::Event(mut event) = ClientMessage::decode(&bytes).unwrap() else {
            panic!("Expected an event")
        };
        event.space = self.app.0.to_vec();
        ClientMessage::Event(event)
    }

    async fn send(&self, page: &mut Socket, handler: &str, text: &str, n: u8) {
        let number = self.lock.handlers.active[handler];
        let event = self.typed(page, number, text, n);
        Self::submit(page, event, None).await;
    }

    async fn submit(page: &mut Socket, event: ClientMessage, branch: Option<u64>) {
        let bytes = event.encode_scoped(branch).unwrap();
        page.send(Message::Binary(bytes.into())).await.unwrap();
    }

    async fn committed(page: &mut Socket, count: usize) {
        for outcome in Self::outcomes(page, count).await {
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        }
    }

    /// Waits for the outcomes of `count` events.
    async fn outcomes(page: &mut Socket, count: usize) -> Vec<Outcome> {
        let mut outcomes = vec![];
        while outcomes.len() < count {
            // An update of the page can arrive before the answer.
            if let ServerMessage::Frame(frame) = socket::receive(page).await {
                outcomes.extend(frame.outcomes.into_iter().map(|outcome| outcome.kind));
            }
        }
        outcomes
    }

    /// Whether a link to the address opens. `None` if the page does not show it.
    fn opens(&self, first: FirstMessage, url: &str) -> Option<bool> {
        let first = ServerMessage::First(FirstMessage { seq: 1, ..first });
        let mut core = commonfabric_core_abi::Core::default();
        let reply = core.deliver(&first.encode().unwrap());
        assert!(reply.starts_with(b"CRAB\x01\0"), "{}", reply.escape_ascii());
        let drawn = core.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
        let url: Vec<u8> = url.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let places = drawn.windows(url.len()).filter(|part| *part == url).count();
        // The target of the link is one place more.
        let links = places.checked_sub(self.texts)?;
        assert!(links < 2, "{places}");
        Some(links == 1)
    }

    /// The page shows the address to `person`, and its link opens as `opens` says.
    async fn check(&self, person: u8, url: &str, opens: bool) {
        let (_page, first) = self.show(person).await;
        assert_eq!(self.opens(first, url), Some(opens), "{person} {url}");
        // A page with an older core leaves the decision to the server.
        let address = format!("ws://{}/ws", self.server.addr);
        let features = vec!["base".into()];
        let browser = socket::browser();
        let (older, _) = socket::open_with_features(address, person, browser, None, features).await;
        let (space, instance) = (self.app.0.to_vec(), self.app.1.to_vec());
        let (_page, first) = socket::subscription(older, space, instance, false, self.view).await;
        assert_eq!(self.opens(first, url), Some(opens), "older: {person} {url}");
    }
}

async fn instantiate_page(server: &Server, source: &str) -> (FrameMessage, PlanLock, Space) {
    let source = source
        .replace("FIRST", &did(&id(1)))
        .replace("SECOND", &did(&id(2)));
    let modules = [("main.tsx", &*source)];
    instantiate_bound_root(server, "main.tsx", &modules, |_| Default::default()).await
}

/// Each handler stores the address in a field with labels of its own. The space
/// has no class for them before the first event.
#[tokio::test]
async fn t_label_42_a_typed_address_opens_whatever_the_limits_of_its_field() {
    for (source, handlers) in [
        (PAGE, &["entry#sign", "entry#note"][..]),
        (PRIVATE, &["entry#keep"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let created = instantiate_page(&server, source).await;
        let open = Open::new(&server, &created, "entry#Page.[UI]").await;
        let (mut page, _) = open.show(1).await;
        for (n, handler) in (1..).step_by(2).zip(handlers) {
            // The second event finds the class that the first one added, also if
            // the server runs both together.
            let urls = [n, n + 1].map(|n| (n, format!("https://example.org/{n}")));
            for (n, url) in &urls {
                open.send(&mut page, handler, url, *n).await;
            }
            Open::committed(&mut page, 2).await;
            for (_, url) in &urls {
                for person in [1, 2] {
                    open.check(person, url, true).await;
                }
            }
        }
        drop(page);
        server.stop().await;
    }
}

/// The page declares the control. A call by the verb's export has none.
#[tokio::test]
async fn t_label_42_an_address_in_a_call_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let created = instantiate_page(&server, PAGE).await;
    let open = Open::new(&server, &created, "entry#Page.[UI]").await;
    let mut caller = server.connect(1).await;
    let url = "https://example.org/called";
    let argument = Argument::Text(url.into());
    call(&mut caller, open.app, "note", 7, vec![("value", argument)]).await;
    open.check(1, url, false).await;
    drop(caller);
    server.stop().await;
}

/// A branch adds no class to the space. The address keeps its mark there only
/// if somebody typed one outside the branch before. A call adds the class of
/// the same text without the mark.
#[tokio::test]
async fn t_label_42_an_address_typed_on_a_branch_opens_if_the_space_has_its_class() {
    for known in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let created = instantiate_page(&server, PRIVATE).await;
        let open = Open::new(&server, &created, "entry#Page.[UI]").await;
        let space = created.2;
        let (mut first, _) = open.show(1).await;
        let mut owner = server.connect(1).await;
        let before = "https://example.org/before";
        if known {
            open.send(&mut first, "entry#keep", before, 2).await;
            Open::committed(&mut first, 1).await;
        }
        let argument = Argument::Text(before.into());
        call(&mut owner, open.app, "keep", 7, vec![("value", argument)]).await;
        drop(first);
        let file = sharded_path(&dir.path().join("directory/data"), space.0).join("space.sqlite");
        let read = commonfabric_core_store::binding::ParkedRead::open(file).unwrap();
        let at = one(read.head().batch.to_le_bytes());
        let fork = invoke(&mut owner, event(space, 9, SpaceVerbId::Branch, at, None)).await;
        let Value::Bytes(branch) = result(&fork) else {
            panic!("{fork:?}")
        };
        let forked = branch.clone();
        let branch = Some(u64::from_le_bytes(branch.as_slice().try_into().unwrap()));

        let (mut page, _) = open.show_on(1, branch).await;
        let url = "https://example.org/on-a-branch";
        let typed = open.typed(&page, open.lock.handlers.active["entry#keep"], url, 1);
        Open::submit(&mut page, typed, branch).await;
        Open::committed(&mut page, 1).await;
        let (_reader, first) = open.show_on(1, branch).await;
        assert_eq!(open.opens(first, url), Some(known));
        let (_reader, first) = open.show(1).await;
        assert_eq!(open.opens(first, url), None);
        // The same handler is an exported verb. The recorded page press
        // still counts as typed when the branch runs again on the main page.
        if known {
            let merge = event(space, 10, SpaceVerbId::Merge, one(forked), None);
            let merged = invoke(&mut owner, merge).await;
            assert_merge(result(&merged), &[None]);
            open.check(1, url, true).await;
        }
        drop((page, owner));
        server.stop().await;
    }
}

/// A program can send what a control sends. Without a page nobody typed it into
/// a control.
#[tokio::test]
async fn t_label_42_an_event_of_a_session_without_a_page_has_no_mark() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let created = instantiate_page(&server, PAGE).await;
    let open = Open::new(&server, &created, "entry#Page.[UI]").await;
    let mut session = open.browser(1).await;
    // The person may write the text, so it is stored.
    let url = "https://example.org/sent-without-a-page";
    open.send(&mut session, "entry#note", url, 1).await;
    Open::committed(&mut session, 1).await;
    open.check(1, url, false).await;
    // The same event from a page of this session has the mark.
    let (mut page, _) = open.show(1).await;
    let url = "https://example.org/sent-with-a-page";
    open.send(&mut page, "entry#note", url, 2).await;
    Open::committed(&mut page, 1).await;
    open.check(1, url, true).await;
    drop((session, page));
    server.stop().await;
}

/// The message box of Bookmarks supplies the address, and its handler trims it.
#[tokio::test]
async fn t_label_42_an_address_sent_from_the_box_of_bookmarks_opens() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = include_str!("../../../../../patterns/apps/bookmarks/main.tsx");
    let created = instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
        Default::default()
    })
    .await;
    // The button that removes a bookmark also names its address.
    let open = Open {
        texts: 2,
        ..Open::new(&server, &created, "entry#Bookmarks.[UI]").await
    };
    let (mut page, _) = open.show(2).await;
    open.send(&mut page, "entry#add", " https://example.org/sent ", 1)
        .await;
    Open::committed(&mut page, 1).await;
    let mut caller = server.connect(1).await;
    let text = |text: &str| Argument::Text(text.into());
    let arguments = vec![
        ("url", text("https://example.org/saved")),
        ("title", text("")),
        ("description", text("")),
    ];
    call(&mut caller, open.app, "save", 2, arguments).await;
    for person in [1, 2] {
        open.check(person, "https://example.org/sent", true).await;
        open.check(person, "https://example.org/saved", false).await;
    }
    drop((page, caller));
    server.stop().await;
}
