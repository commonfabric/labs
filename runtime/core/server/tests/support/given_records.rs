//! A page gives its part a record of an `interface` of which it has no list.

use super::{
    instance_bindings::{instance, save_with},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_compiler::PlanLock;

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
