//! A page that asks for its view again while the view is open.

use super::{
    instance_bindings::{instance, open_view, root_instance, save_next},
    part_lookups::call,
    *,
};
use commonfabric_core_abi::session::Closing;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
type Shown = {[UI]:JSX.Element};
const Card = pattern<{text:string},Shown>((s:PatternState<{text:string}>)=>({[UI]:<p>{s.text}</p>}));
type State = {selected?:InstanceRef<Shown>; title:Default<string,"first title">; cards:Default<{card:InstanceRef<Shown>}[],[]>};
const add = handler<{text:string},State>(({text},s)=>{const card:InstanceRef<Shown> = Card({text}); s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main><h1>VERSION {s.title}</h1>SHOWN</main>
}));
"#;

fn page(version: &str, shown: &str) -> String {
    let source = PAGE.replace("VERSION", version).replace("SHOWN", shown);
    if shown == SELECTED {
        source
    } else {
        source.replace("selected?:InstanceRef<Shown>; ", "")
    }
}

fn subscribe_again(
    app: Space,
    view: u32,
    request_id: u32,
    first: Option<&FirstMessage>,
) -> Vec<u8> {
    let ClientMessage::Subscribe(mut message) =
        ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap()
    else {
        unreachable!()
    };
    message.request_id = request_id;
    message.positions = first.map(|first| first.positions);
    ClientMessage::Subscribe(message).encode().unwrap()
}

async fn first(tab: &mut Socket, title: &str, request: Vec<u8>) -> FirstMessage {
    match open_view(tab, request).await {
        ServerMessage::First(first) => first,
        other => panic!("{title}: {other:?}"),
    }
}

const CARDS: &str = "{s.cards.map(row=><section>{row.card}</section>)}";
const SELECTED: &str = "{s.selected}{s.cards.map(row=><section>{row.card}</section>)}";

/// Opens the page of the root, and then of another instance. The queue of the
/// space draws the first, and also the second unless it binds a card.
async fn two_pages(server: &Server, shown: &str) -> (Socket, Space, PlanLock, Vec<Page>) {
    let source = page("one", shown);
    let modules = [("main.tsx", source.as_str())];
    let (mut owner, lock, space) = save_first(server, 1, 1, "main.tsx", &modules, true).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let apps = [
        ("root", root_instance(&mut owner, space, &lock, 2).await),
        (
            "another instance",
            instance(&mut owner, space, &lock, 3, &[]).await,
        ),
    ];
    for (n, (_, app)) in apps.iter().enumerate() {
        let text = Argument::Text("card".into());
        call(&mut owner, *app, "add", 10 + n as u8, vec![("text", text)]).await;
    }
    let mut pages = vec![];
    for (name, app) in apps {
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let title = format!("{name} {shown:?}");
        let held = first(&mut tab, &title, subscription(app.0, app.1, view)).await;
        pages.push(Page {
            title,
            app,
            view,
            tab,
            held,
        });
    }
    (owner, space, lock, pages)
}

struct Page {
    title: String,
    app: Space,
    view: u32,
    tab: Socket,
    held: FirstMessage,
}

impl Page {
    /// Subscribes again as the browser does, which names the positions that it
    /// has reached.
    async fn again(&mut self, request: u32, positions: bool) -> FirstMessage {
        let held = positions.then_some(&self.held);
        let message = subscribe_again(self.app, self.view, request, held);
        let title = format!("{}, request {request}", self.title);
        let reply = first(&mut self.tab, &title, message).await;
        assert_eq!(reply.request_id, request, "{title}");
        reply
    }
}

/// CLIENT-26. An event for an earlier plan makes the client subscribe again on
/// the same identifier.
#[tokio::test]
async fn an_open_view_is_sent_again_on_the_same_identifier() {
    for shown in ["", CARDS, SELECTED] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (_, _, _, pages) = two_pages(&server, shown).await;
        for mut page in pages {
            for (request, positions) in [(20, true), (21, false), (22, true)] {
                let reply = page.again(request, positions).await;
                assert_eq!(reply.rows, page.held.rows, "{}", page.title);
            }
        }
        server.stop().await;
    }
}

/// CLIENT-25. The client may subscribe again at once after a save, so the page
/// keeps what it shows until then. The queue closes its connections instead.
#[tokio::test]
async fn a_save_lets_an_open_view_subscribe_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space, lock, mut pages) = two_pages(&server, SELECTED).await;
    for page in &mut pages {
        page.again(20, true).await;
    }
    let options = options(4, Condition::ExpectedRevision(1));
    let next = page("two", SELECTED);
    let (saved, _) = save_next(&mut owner, space, &next, &lock, options).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let [mut root, mut other]: [Page; 2] = pages.try_into().ok().unwrap();

    let closing = Control::decode(&next_binary(&mut root.tab).await).unwrap();
    let restart = matches!(
        closing,
        Control::Closing {
            reason: Closing::Restart,
            ..
        }
    );
    assert!(restart, "{closing:?}");

    let end = ServerMessage::decode(&next_binary(&mut other.tab).await).unwrap();
    let ServerMessage::Refusal(end) = end else {
        panic!("{end:?}")
    };
    assert_eq!((end.sub_id, end.request_id), (other.view, 20));
    let busy = Refusal::Busy { retry_after_ms: 0 };
    assert_eq!(end.reason, busy);
    let reply = other.again(21, true).await;
    assert_ne!(reply.dictionaries.plans, other.held.dictionaries.plans);
    server.stop().await;
}

async fn next_binary(tab: &mut Socket) -> Vec<u8> {
    let next = async {
        loop {
            if let Message::Binary(bytes) = tab.next().await.unwrap().unwrap() {
                break bytes.to_vec();
            }
        }
    };
    timeout(LIMIT, next).await.unwrap()
}
