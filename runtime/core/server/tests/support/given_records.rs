//! A page gives its part a record of an `interface` of which it has no list.

use super::{
    instance_bindings::{instance, open_view, pattern, save_with},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// Shows a part with its title, and creates another part with the title.
const PAGE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
interface Shown {text:string}
const Part = pattern((s:PatternState<{item?:Item}>)=>({
    text:s.item?.text ?? "none",[UI]:<p>{`part ${s.item?.text ?? "none"}`}</p>
}));
type State = {title:Default<string,"first">;made:Default<{one:InstanceRef<Shown>}[],[]>};
const make = handler<void,State>((_,s)=>{
    const one:InstanceRef<Shown> = Part({item:{text:s.title,hidden:"b"}});
    s.made.push({one});
    s.title="second";
});
export const Page = pattern((s:PatternState<State>)=>({
    make:make(s),
    [UI]:<main><Part item={{text:s.title,hidden:"b"}}/>{s.made.map(row=><i>{`made ${row.one.text}`}</i>)}</main>
}));
export default Page;
"#;

#[tokio::test]
async fn a_part_shows_the_record_that_its_page_gives() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 98).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([97; 32])).unwrap();
    let lock = save_with(&mut owner, space, PAGE, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let (mut tab, first) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&first, "part first"));
    call(&mut owner, app, "make", 3, vec![]).await;
    tab.follow("Page", vec!["part second", "made first"]).await;
}

/// Offers a record with a field that only one person may read after `hide`.
const ROOT: &str = r#"
import {pattern,handler,type PatternState,type Default,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Item {text:string;hidden:Confidential<string,Mine>}
type State = {items:Default<Item[],[]>};
const write = handler<{text:string},State>(({text},s)=>{s.items.push({text,hidden:"nothing"});});
const hide = handler<{text:Confidential<string,Mine>},State>(({text},s)=>{for (const item of s.items) item.hidden=text;});
export const Root = pattern((s:PatternState<State>)=>({
    write:write(s),hide:hide(s),item:s.items.map(({text,hidden})=>({text,hidden})).at(-1)
}));
"#;

/// Gives a part the record that the root of the space offers.
const WISHING: &str = r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
const Part = pattern((s:PatternState<{item:Item}>)=>({
    [UI]:<section><p>{`text ${s.item.text}`}</p><p>{`hidden ${s.item.hidden}`}</p></section>
}));
export const Page = pattern((s:PatternState<{item?:Wish<Item,"space","item">}>)=>({
    [UI]:<main><h1>Page</h1>{isReady(s.item) && s.item!==undefined && <Part item={s.item}/>}</main>
}));
"#;

/// The part follows the record. Someone who may not read one of its fields still
/// gets the page, and the server does not send them that field. Today the whole
/// record is missing for them, and the part with it.
#[tokio::test]
async fn a_part_follows_a_wished_record_that_its_viewer_may_read() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root = (space.0, root.as_slice().try_into().unwrap());
    let reader = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 9, reader).await;
    let lock = pattern(&mut owner, space, WISHING, 20).await;
    let app = instance(&mut owner, space, &lock, 21, &[]).await;
    let text = |text: &str| vec![("text", Argument::Text(text.into()))];
    call(&mut owner, root, "write", 28, text("open")).await;
    call(&mut owner, root, "hide", 29, text("private")).await;
    let mut tabs = vec![];
    for (signer, reads) in [(1, true), (2, false)] {
        let url = format!("ws://{}/ws", server.addr);
        let mut socket = socket::authenticate_url(url.clone(), signer).await;
        let view = lock.views.active["entry#Page.[UI]"];
        let sent = open_view(&mut socket, subscription(app.0, app.1, view)).await;
        let sent = sent.encode().unwrap();
        assert_eq!(paints(&sent, "private"), reads, "{signer}");

        let socket = socket::authenticate_url(url, signer).await;
        let (tab, shown) = Tab::show(socket, "Page", app, &lock).await;
        assert!(paints(&shown, "Page"), "{signer}");
        assert_eq!(paints(&shown, "hidden private"), reads, "{signer}");
        assert!(!reads || paints(&shown, "text open"), "{signer}");
        tabs.push(tab);
    }
    call(&mut owner, root, "write", 30, text("changed")).await;
    tabs[0].follow("Page", vec!["text changed"]).await;
}
