//! What a page receives beside the drawings of its parts (CONN-7).

use super::{
    instance_bindings::{instance, root_instance},
    part_lookups::{Tab, call, times},
    part_requirements::text,
    *,
};

/// The server draws the parts, because `Card` writes a field of the page. Only
/// the parts read `body`. The page shows `name` too, and a button sends `code`.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type PatternState,type PerSpace} from "@commonfabric/pattern-language";
type Row = {name:string;code:string;body:{text:string}};
type Count = {count:PerSpace<Default<number,0>>};
type State = Count & { sent:Default<string,"">; rows:Default<Row[],[]>};
const press = handler<{},Count>((_,s)=>{s.count+=1;});
const send = handler<{code:string},Pick<State,"sent">>(({code},s)=>{s.sent=code;});
const add = handler<{text:string},Pick<State,"rows">>(({text},s)=>{s.rows.push({name:"name one",code:"code one",body:{text}});});
const write = handler<{text:string},Pick<State,"rows">>(({text},s)=>{for (const row of s.rows) row.body={text};});
const Inner = pattern((s:PatternState<{body:{text:string}}>)=>({[UI]:<i>{s.body.text}</i>}));
const Card = pattern((s:PatternState<Count & {name:string;code:string;body:{text:string}}>)=>({
    [UI]:<section><button onClick={press(s)}>{s.name} {s.code}</button><Inner body={s.body}/></section>
}));
export const Page = pattern((s:PatternState<State>)=>{
    const sends=send(s);
    return {
        add:add(s), write:write(s),
        [UI]:<main>{s.rows.map(row=><li><b>{row.name}</b>
            <button onClick={()=>sends({code:row.code})}>Send</button>
            <Card count={s.count} name={row.name} code={row.code} body={row.body}/></li>)}</main>
    };
});
"#;

/// A tab can stay open over an update of the server. Its browser reads the value
/// of every column, so it still gets them all.
#[tokio::test]
async fn a_page_gets_what_only_its_parts_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", PAGE)];
    let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
    // The queue of the space draws the page of its root. The directory draws
    // those of the other instances.
    for (n, name) in [(10, "root"), (20, "another instance")] {
        let app = match name {
            "root" => root_instance(&mut owner, space, &lock, n).await,
            _ => instance(&mut owner, space, &lock, n, &[]).await,
        };
        call(&mut owner, app, "add", n + 1, text("text", "body one")).await;
        // `Inner` draws the text. The rows of the page and of `Card` pass it on.
        let mut tabs = vec![];
        for (features, copies) in [(vec!["base"], 3), (vec!["base", "drawn-parts"], 1)] {
            let title = format!("{name} {features:?}");
            let (tab, first) = Tab::open_as(&server, &features, &title, app, &lock).await;
            assert_eq!(times(&first, "body one"), 1, "{title}");
            assert_eq!(times(&tab.first, "body one"), copies, "{title}");
            // The page shows the name and sends the code, so it keeps these.
            for kept in ["name one", "code one"] {
                let sent = if copies == 1 { 2 } else { 3 };
                assert_eq!(times(&tab.first, kept), sent, "{title}: {kept}");
            }
            tabs.push((title, tab));
        }
        call(&mut owner, app, "write", n + 2, text("text", "body two")).await;
        for (title, mut tab) in tabs {
            let update = tab.follow(&title, vec!["body two"]).await;
            assert_eq!(times(&update, "body two"), 1, "{title}");
        }
    }
    server.stop().await;
}
