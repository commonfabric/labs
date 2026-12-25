//! A page that asks for its view again while the view is open.

use super::{
    instance_bindings::{instance, open_view, pattern, save_next},
    part_lookups::call,
    *,
};

const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
type Shown = {[UI]:JSX.Element};
const Card = pattern<{text:string},Shown>((s:PatternState<{text:string}>)=>({[UI]:<p>{s.text}</p>}));
type State = {title:Default<string,"first title">; cards:Default<{card:InstanceRef<Shown>}[],[]>};
const add = handler<{text:string},State>(({text},s)=>{const card:InstanceRef<Shown> = Card({text}); s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main><h1>VERSION {s.title}</h1>SHOWN</main>
}));
"#;

fn page(version: &str, shown: &str) -> String {
    PAGE.replace("VERSION", version).replace("SHOWN", shown)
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

/// CLIENT-26. An event for an earlier plan makes the client subscribe again on
/// the same identifier, with the positions that it has reached.
#[tokio::test]
async fn an_open_view_is_sent_again_on_the_same_identifier() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let cards = "{s.cards.map(row=><section>{row.card}</section>)}";
    for (n, shown) in [(1, ""), (40, cards)] {
        let lock = pattern(&mut owner, space, &page("one", shown), n).await;
        // The queue draws the first instance of a pattern, and the directory
        // draws the others.
        for (n, route) in [(n + 1, "queue"), (n + 10, "directory")] {
            let app = instance(&mut owner, space, &lock, n, &[]).await;
            let text = commonfabric_core_protocol::argument::Argument::Text("card".into());
            call(&mut owner, app, "add", n + 1, vec![("text", text)]).await;
            let url = format!("ws://{}/ws", server.addr);
            let mut tab = socket::authenticate_url(url, 1).await;
            let view = lock.views.active["entry#Page.[UI]"];
            let held = first(&mut tab, "open", subscription(app.0, app.1, view)).await;
            for (request, positions) in [(20, Some(&held)), (21, None), (22, Some(&held))] {
                let again = subscribe_again(app, view, request, positions);
                let title = format!("{route}, {shown:?}, request {request}");
                let reply = first(&mut tab, &title, again).await;
                assert_eq!(reply.request_id, request, "{title}");
                assert_eq!(reply.rows, held.rows, "{title}");
            }
        }
    }
    server.stop().await;
}

/// CLIENT-25. A save ends the views of a page that shows instances. The client
/// may subscribe again at once, so the page keeps what it shows until then.
#[tokio::test]
async fn a_save_lets_an_open_view_subscribe_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = page("one", "{s.cards.map(row=><section>{row.card}</section>)}");
    let lock = pattern(&mut owner, space, &source, 1).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let mut tabs = vec![];
    for n in [2, 3] {
        let app = instance(&mut owner, space, &lock, n, &[]).await;
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let held = first(&mut tab, "open", subscription(app.0, app.1, view)).await;
        tabs.push((n, app, tab, held));
    }
    let options = options(4, Condition::ExpectedRevision(1));
    let next = source.replace("one", "two");
    let (saved, _) = save_next(&mut owner, space, &next, &lock, options).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    for (n, app, mut tab, held) in tabs {
        let title = format!("instance {n}");
        let end = timeout(LIMIT, async {
            loop {
                if let Message::Binary(bytes) = tab.next().await.unwrap().unwrap() {
                    break ServerMessage::decode(&bytes).unwrap();
                }
            }
        });
        let end = end.await.unwrap();
        let ServerMessage::Refusal(end) = end else {
            panic!("{title}: {end:?}")
        };
        assert_eq!((end.sub_id, end.request_id), (view, 9), "{title}");
        assert!(
            matches!(end.reason, Refusal::Busy { .. }),
            "{title}: {end:?}"
        );

        let again = subscribe_again(app, view, 20, Some(&held));
        let reply = first(&mut tab, &title, again).await;
        assert_ne!(reply.dictionaries.plans, held.dictionaries.plans, "{title}");
    }
    server.stop().await;
}
