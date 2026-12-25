//! Pages whose view needs more than one evaluation may use (READ-20).

use super::{
    instance_bindings::{designate, instance, open_view, pattern, save_with, space_for_root},
    part_lookups::call,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

/// The view makes a text whose length is a stored number.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Note = {text:string};
type State = {size:Default<number,3>; notes:Confidential<Default<Note[],[]>,Owner>};
const resize = handler<{size:number},Pick<State,"size">>(({size},s)=>{s.size=size;});
const keep = handler<{text:Confidential<string,Owner>},Pick<State,"notes">>(({text},s)=>{s.notes.push({text});});
export const Page = pattern((s:PatternState<State>)=>({
    resize:resize(s), keep:keep(s),
    [UI]: <main><h1>{`size ${"x".repeat(s.size).length}`}</h1><p>{s.notes.length}</p></main>
}));
"#;

fn size(size: f64) -> Vec<(&'static str, Argument)> {
    vec![("size", Argument::Number(Number::new(size)))]
}

async fn answer(server: &Server, viewer: u8, app: Space, lock: &PlanLock) -> ServerMessage {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut tab, subscription(app.0, app.1, view)).await
}

/// The first visit names the limit, for the root of a space and for any other
/// instance. It names it only for a person who may see what the page was given.
#[tokio::test]
async fn a_page_that_needs_too_much_names_the_limit_that_it_reached() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let source = PAGE.replace("OWNER", &did(&id(1)));
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let root_lock = save_with(&mut owner, space, &source, 1, lock).await;
    let root = instance(&mut owner, space, &root_lock, 2, &[]).await;
    designate(&mut owner, root).await;
    let lock = pattern(&mut owner, space, &source, 3).await;
    let other = instance(&mut owner, space, &lock, 4, &[]).await;
    for (n, (app, lock)) in [(root, &root_lock), (other, &lock)].into_iter().enumerate() {
        let nonce = 50 + 10 * n as u8;
        call(&mut owner, app, "resize", nonce, size(2e7)).await;
        for viewer in [1, 2] {
            let reply = answer(&server, viewer, app, lock).await;
            let ServerMessage::Refusal(refusal) = reply else {
                panic!("{reply:?}")
            };
            let Refusal::Limit { limit, .. } = refusal.reason else {
                panic!("{refusal:?}")
            };
            assert!(
                matches!(limit, call::Limit::ValueBytes | call::Limit::Fuel),
                "{limit:?}"
            );
        }
        let text = vec![("text", Argument::Text("private".into()))];
        call(&mut owner, app, "keep", nonce + 1, text).await;
        for (viewer, named) in [(1, true), (2, false)] {
            let reply = answer(&server, viewer, app, lock).await;
            let ServerMessage::Refusal(refusal) = reply else {
                panic!("{reply:?}")
            };
            let limit = matches!(refusal.reason, Refusal::Limit { .. });
            assert_eq!(limit, named, "{viewer} {refusal:?}");
        }
        call(&mut owner, app, "resize", nonce + 2, size(3.0)).await;
        let reply = answer(&server, 1, app, lock).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
    server.stop().await;
}
