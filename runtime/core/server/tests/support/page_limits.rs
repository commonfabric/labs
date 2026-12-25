//! Pages whose view needs more than one evaluation may use (READ-20).

use super::{
    instance_bindings::{designate, instance, open_view, pattern, save_with, space_for_root},
    part_lookups::call,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;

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

fn size(size: f64) -> Vec<(&'static str, Argument)> {
    vec![("size", Argument::Number(Number::new(size)))]
}

async fn answer(server: &Server, viewer: u8, app: Space, lock: &PlanLock) -> ServerMessage {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut tab, subscription(app.0, app.1, view)).await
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
    names_the_limit(
        "Confidential<Default<Note[],[]>,Owner>",
        "Confidential<string,Owner>",
        false,
    )
    .await;
}

/// The owner is always told the limit, and the other reader if `named`.
async fn names_the_limit(notes: &str, text: &str, named: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let source = PAGE.replace("NOTES", notes).replace("TEXT", text);
    let source = source.replace("OWNER", &did(&id(1)));
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let root_lock = save_with(&mut owner, space, &source, 1, lock).await;
    let root = instance(&mut owner, space, &root_lock, 2, &[]).await;
    designate(&mut owner, root).await;
    let lock = pattern(&mut owner, space, &source, 3).await;
    let other = instance(&mut owner, space, &lock, 4, &[]).await;
    for (n, (app, lock)) in [(root, &root_lock), (other, &lock)].into_iter().enumerate() {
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

/// A page can read the first rows of a list from an index and leave the list
/// itself out. What it loaded is public then, and only the label of the query
/// tells that the limit depends on a private value.
const FIRST_NOTES: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Note = {size:Confidential<number,Owner>};
type State = {notes:Default<Note[],[]>};
const keep = handler<{size:Confidential<number,Owner>},State>(({size},s)=>{s.notes.push({size});});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s),
    [UI]: <main>{s.notes.slice(0,2).map((note)=><p>{`size ${"x".repeat(note.size).length}`}</p>)}</main>
}));
"#;

#[tokio::test]
async fn a_limit_is_not_named_when_a_row_from_an_index_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let source = FIRST_NOTES.replace("OWNER", &did(&id(1)));
    let lock = pattern(&mut owner, space, &source, 3).await;
    let app = instance(&mut owner, space, &lock, 4, &[]).await;
    call(&mut owner, app, "keep", 50, size(2e7)).await;
    for viewer in [2, 1] {
        let reply = answer(&server, viewer, app, &lock).await;
        let ServerMessage::Refusal(refusal) = reply else {
            panic!("{viewer} {reply:?}")
        };
        let named = matches!(refusal.reason, Refusal::Limit { .. });
        assert_eq!(named, viewer == 1, "{viewer} {refusal:?}");
    }
    server.stop().await;
}
