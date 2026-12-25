//! A root page with a list of instances that one of its handlers makes.

use super::{
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_protocol::argument::Argument;

const ROOMS: &str = r#"
import {pattern,handler,UI,type PatternState,type InstanceRef,type Default,type PerUser}
    from "@commonfabric/pattern-language";
type About = {title:string;topic:Default<string,"No topic">;mark:PerUser<Default<string,"No mark">>};
export const Room = pattern((s:PatternState<About>)=>({
    title:s.title, topic:s.topic,
    [UI]: <section><h2>{s.title}</h2><p>{s.topic}</p><i>{s.mark}</i></section>
}));
type Named = InstanceRef<{title:string;topic:string}>;
type Entry = {room:Named};
type State = {rooms:Default<Entry[],[]>};
const open = handler<{title:string;topic:string},State>(({title,topic},s)=>{
    const room: Named = Room({title,topic});
    s.rooms.push({room});
});
export const Page = pattern((s:PatternState<State>)=>({
    open:open(s),
    [UI]: <main>{s.rooms.map(row=><article>{row.room}<b>{row.room.topic}</b></article>)}</main>
}));
"#;

/// Everybody sees the values that each instance was made with, and the default
/// of a field of their own. A restart changes nothing.
#[tokio::test]
async fn a_root_page_shows_the_values_of_the_instances_that_its_handler_made() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", ROOMS)];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    commit(&mut owner, space, 20, SpaceVerb::Revoke(person(2))).await;
    commit(
        &mut owner,
        space,
        21,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    for (n, title, topic) in [(30, "First", "Birds"), (31, "Second", "Trees")] {
        let text = |value: &str| Argument::Text(value.into());
        let arguments = vec![("title", text(title)), ("topic", text(topic))];
        call(&mut owner, app, "open", n, arguments).await;
    }
    for restarted in [false, true] {
        for viewer in [1, 2] {
            let url = format!("ws://{}/ws", server.addr);
            let socket = socket::authenticate_url(url, viewer).await;
            let (_tab, render) = Tab::show(socket, "root", app, &lock).await;
            let texts = ["First", "Birds", "Second", "Trees", "No topic", "No mark"];
            let shown = texts.map(|text| times(&render, text));
            let case = format!("person {viewer}, restarted {restarted}");
            assert_eq!(shown, [1, 2, 1, 2, 0, 2], "{case}");
        }
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }
    server.stop().await;
}
