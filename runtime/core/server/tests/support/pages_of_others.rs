//! Trial: whether a page in a Home follows what it looks up there.

use super::{
    instance_bindings::{instance, open_view, pattern},
    part_lookups::{paint, paints},
    *,
};
use commonfabric_core_abi::Core;
use commonfabric_core_compiler::PlanLock;

/// The root of a Home, which offers a value of the person who looks at it.
const HOME: &str = r#"
import {pattern,handler,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {mine:PerUser<Default<number,0>>};
const count = handler<void,State>((_,s)=>{s.mine += 1;});
export const Page = pattern((s:PatternState<State>)=>({count:count(s), shown:`mine ${s.mine}`}));
"#;

/// Looks a value up in the Home. The instance that can be absent makes the
/// directory compute the page.
const LOOKUP: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {topic?:InstanceRef<{title:string}>; shown?:Wish<string,"home","shown">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main><b>{s.shown===undefined||isUnavailable(s.shown)?"nothing":`home ${s.shown}`}</b>
        <p>{s.topic===undefined||isUnavailable(s.topic.title)?"no topic":s.topic.title}</p></main>
}));
"#;

struct Tab {
    person: u8,
    socket: Socket,
    core: Core,
    painted: Vec<u8>,
}

impl Tab {
    async fn open(server: &Server, person: u8, app: Space, lock: &PlanLock) -> Self {
        // A connection of another kind gets rows, which the browser cannot read.
        let url = format!("ws://{}/ws", server.addr);
        let (mut socket, _) = socket::open_with_reader(url, person, socket::browser(), None).await;
        let request = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
        let first = open_view(&mut socket, request).await;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let mut core = Core::default();
        let painted = paint(&mut core, &first.encode().unwrap());
        Self {
            person,
            socket,
            core,
            painted,
        }
    }

    /// Waits until the page has painted a text, and forgets what it painted.
    async fn shows(&mut self, text: &str) {
        while !paints(&self.painted, text) {
            let limit = std::time::Duration::from_secs(20);
            let message = match timeout(limit, self.socket.next()).await {
                Ok(Some(Ok(Message::Binary(message)))) => message,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                other => {
                    let painted = self.painted.iter().copied().filter(|b| *b != 0);
                    let painted = painted.collect::<Vec<_>>();
                    let painted = painted.escape_ascii();
                    panic!(
                        "{other:?} before person {} saw {text:?}: {painted}",
                        self.person
                    )
                }
            };
            self.painted.extend(paint(&mut self.core, &message));
        }
        self.painted.clear();
    }
}

/// The page finds the value through the root of the Home, which is another
/// instance. The value belongs to the person alone.
#[tokio::test]
async fn a_page_in_a_home_follows_what_it_looks_up_there() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", HOME)];
    let made = install_instance(&server, 1, "main.tsx", &modules, |_| [].into(), true);
    let (frame, _, space) = made.await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let lock = pattern(&mut owner, space, LOOKUP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let mut tab = Tab::open(&server, 1, app, &lock).await;
    tab.shows("home mine 0").await;
    for n in 1..=2 {
        invoke_unit(&mut owner, home, "count", 30 + n).await;
        tab.shows(&format!("home mine {n}")).await;
    }
    server.stop().await;
}
