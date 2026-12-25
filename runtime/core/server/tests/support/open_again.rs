//! A page that asks for its view again while the view is open.

use super::{
    instance_bindings::{instance, pattern, save_next},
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
            let first = subscribe(&mut tab, app, view).await;
            for (request, positions) in [(20, Some(&first)), (21, None), (22, Some(&first))] {
                let again = subscribe_again(app, view, request, positions);
                let reply = ServerMessage::decode(&exchange(&mut tab, again).await).unwrap();
                let title = format!("{route}, {shown:?}, request {request}");
                let ServerMessage::First(reply) = reply else {
                    panic!("{title}: {reply:?}")
                };
                assert_eq!(reply.request_id, request, "{title}");
                assert_eq!(reply.rows, first.rows, "{title}");
            }
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn probe_a_save_and_open_views() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let cards = "{s.cards.map(row=><section>{row.card}</section>)}";
    for (n, shown) in [(1, ""), (40, cards)] {
        let lock = pattern(&mut owner, space, &page("one", shown), n).await;
        let mut tabs = vec![];
        for (n, route) in [(n + 1, "queue"), (n + 10, "directory")] {
            let app = instance(&mut owner, space, &lock, n, &[]).await;
            let text = commonfabric_core_protocol::argument::Argument::Text("card".into());
            call(&mut owner, app, "add", n + 1, vec![("text", text)]).await;
            for live in [true, false] {
                let url = format!("ws://{}/ws", server.addr);
                let features = ["base", "mount-reuse"].map(String::from).to_vec();
                let kind = socket::browser();
                let (mut tab, _) = socket::open_with_features(url, 1, kind, None, features).await;
                let view = lock.views.active["entry#Page.[UI]"];
                subscribe(&mut tab, app, view).await;
                if live {
                    tabs.push((format!("{route} {shown:?}"), tab));
                }
            }
        }
        let options = options(n + 30, Condition::ExpectedRevision(1));
        let next = page("two", shown);
        let (saved, _) = save_next(&mut owner, space, &next, &lock, options).await;
        assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
        for (title, mut tab) in tabs {
            let wait = std::time::Duration::from_secs(3);
            while let Ok(message) = timeout(wait, tab.next()).await {
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        if let Ok(control) = Control::decode(&bytes) {
                            eprintln!("PROBE {title}: {control:?}");
                            continue;
                        }
                        let text = match FrameMessage::decode_batch(&bytes) {
                            Ok(frame) => format!("{frame:?}"),
                            Err(_) => format!("{:?}", ServerMessage::decode(&bytes)),
                        };
                        eprintln!("PROBE {title}: {}", &text[..text.len().min(700)]);
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    other => {
                        eprintln!("PROBE {title}: {other:?}");
                        break;
                    }
                }
            }
            eprintln!("PROBE {title}: end");
        }
    }
    server.stop().await;
}
