//! A page that shows its reader a value of an instance that only they can open.

use super::{
    instance_bindings::{designate, instance, open_view, pattern, save_as, space_for_root},
    part_lookups::{call, paint, times},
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
/// button and the value of a tab take only text that everyone may read
/// (CLIENT-62), so they stay empty, and the paragraph beside them keeps the text.
/// Another person's page has no text at that place.
#[tokio::test]
async fn a_private_value_of_another_space_leaves_the_rest_of_its_page() {
    let text = "<p>{s.mine.line}</p>";
    let button = "<cf-copy-button text={s.mine.line}/>";
    let tab = "<cf-tab value={s.mine.line}>One</cf-tab>";
    let mut wrong = vec![];
    // The reader is the person who made the page, or another one.
    for (rooted, reader) in [(false, 1), (true, 1), (false, 2), (true, 2)] {
        for (content, shown) in [
            (text.to_string(), 1),
            (button.to_string(), 0),
            (format!("{text}{button}"), 1),
            (format!("{text}{tab}"), 1),
        ] {
            let case = format!("root {rooted}, person {reader}, {content}");
            let dir = tempfile::tempdir().unwrap();
            let creators = serde_json::json!({"creators": {(did(&id(1))): 3, (did(&id(2))): 3}});
            std::fs::write(dir.path().join("creation.json"), creators.to_string()).unwrap();
            let server = Server::start(dir.path(), 99).await;
            let mut owner = server.connect(1).await;
            let shared = space_for_root(&mut owner).await;
            let everyone = SpaceVerb::Grant(Subject::Everyone, Role::Writer);
            commit(&mut owner, shared, 8, everyone).await;

            let mut person = server.connect(reader).await;
            let own = create(&mut person, &genesis(11, reader, 8)).await;
            let own = (id(11), own);
            let notebook = pattern(&mut person, own, NOTEBOOK, 1).await;
            let notebook = instance(&mut person, own, &notebook, 2, &[]).await;
            let line = vec![("text", Argument::Text("a private line".into()))];
            call(&mut person, notebook, "write", 3, line).await;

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
            let instance = Argument::ExternalInstance {
                space,
                instance: id,
            };
            call(&mut person, app, "connect", 7, vec![("notebook", instance)]).await;

            let view = lock.views.active["entry#Page.[UI]"];
            let request = subscription(app.0, app.1, view);
            let url = format!("ws://{}/ws", server.addr);
            let mut page = socket::authenticate_url(url.clone(), reader).await;
            let sent = open_view(&mut page, request.clone()).await;
            let ServerMessage::First(_) = sent else {
                wrong.push(format!("{case}: {sent:?}"));
                continue;
            };
            let painted = paint(&mut Default::default(), &sent.encode().unwrap());
            let counts = ["Around", "a private line"].map(|text| times(&painted, text));
            if counts != [1, shown] {
                wrong.push(format!("{case}: painted {counts:?}"));
            }

            let mut page = socket::authenticate_url(url, 3).await;
            let sent = open_view(&mut page, request).await.encode().unwrap();
            let painted = paint(&mut Default::default(), &sent);
            assert_eq!(times(&painted, "Around"), 1, "{case}");
            assert_eq!(times(&sent, "a private line"), 0, "{case}");
            let line = b"a private line";
            assert!(!sent.windows(line.len()).any(|part| part == line), "{case}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
