//! A page that shows its reader a value of an instance that only they can open.

use super::{
    instance_bindings::{designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_protocol::argument::Argument;

const NOTEBOOK: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {line:Default<string,"">};
const write = handler<{text:string},State>(({text},s)=>{s.line=text;});
export const Page = pattern((s:PatternState<State>)=>({line:s.line, write:write(s)}));
"#;

/// The heading stays. The text belongs to the reader, who may see it. A copy
/// button takes only text that everyone may read (CLIENT-62), so it stays empty.
#[tokio::test]
async fn a_private_value_of_another_space_leaves_the_rest_of_its_page() {
    let text = "<p>{s.mine.line}</p>";
    let button = "<cf-copy-button text={s.mine.line}/>";
    let mut wrong = vec![];
    for rooted in [false, true] {
        for (content, shown) in [
            (text.to_string(), 1),
            (button.to_string(), 0),
            (format!("{text}{button}"), 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let server = Server::start(dir.path(), 99).await;
            let mut owner = server.connect(1).await;
            let shared = space_for_root(&mut owner).await;
            let own = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
            let notebook = pattern(&mut owner, own, NOTEBOOK, 1).await;
            let notebook = instance(&mut owner, own, &notebook, 2, &[]).await;
            let line = vec![("text", Argument::Text("a private line".into()))];
            call(&mut owner, notebook, "write", 3, line).await;

            let source = format!(
                r#"
import {{pattern,handler,UI,type PatternState,type Default,type PerUser,type InstanceRef}} from "@commonfabric/pattern-language";
type Notebook = InstanceRef<{{line:string}}>;
type State = {{title:Default<string,"Around">; mine?:PerUser<Notebook>}};
const connect = handler<{{notebook:Notebook}},State>(({{notebook}},s)=>{{s.mine=notebook;}});
export const Page = pattern((s:PatternState<State>)=>({{
    connect:connect(s),
    [UI]:<main><h1>{{s.title}}</h1>{{s.mine !== undefined && <div>{content}</div>}}</main>
}}));"#
            );
            let lock = save_as(&mut owner, shared, &source, 4, true).await;
            let app = instance(&mut owner, shared, &lock, 6, &[]).await;
            if rooted {
                designate(&mut owner, app).await;
            }
            let (space, id) = notebook;
            let notebook = Argument::ExternalInstance {
                space,
                instance: id,
            };
            call(&mut owner, app, "connect", 7, vec![("notebook", notebook)]).await;

            let url = format!("ws://{}/ws", server.addr);
            let mut socket = socket::authenticate_url(url, 1).await;
            let view = lock.views.active["entry#Page.[UI]"];
            let request = subscription(app.0, app.1, view);
            let sent = instance_bindings::open_view(&mut socket, request).await;
            if !matches!(sent, ServerMessage::First(_)) {
                wrong.push(format!("root {rooted}, {content}: {sent:?}"));
                continue;
            }
            let (_, painted) = Tab::open(&server, "Page", app, &lock).await;
            let counts = ["Around", "a private line"].map(|text| times(&painted, text));
            if counts != [1, shown] {
                wrong.push(format!("root {rooted}, {content}: painted {counts:?}"));
            }
            if shown == 0 && times(&sent.encode().unwrap(), "a private line") != 0 {
                wrong.push(format!("root {rooted}, {content}: sent the text"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
