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

/// With `parts`, the browser draws the parts of this page, because `Note` keeps a
/// field of its own.
const OPENING: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type State = {rows:Default<{name:string;body:string}[],[]>; cards:Default<{card:InstanceRef<{title:string}>}[],[]>};
const add = handler<{text:string},Pick<State,"rows">>(({text},s)=>{s.rows.push({name:"name one",body:text});});
const flip = handler<{},{open:PerSession<Default<boolean,false>>}>((_,s)=>{s.open=!s.open;});
const Note = pattern((s:PatternState<{body:string;open:PerSession<Default<boolean,false>>}>)=>({
    [UI]:<p><button onClick={flip(s)}>{s.open ? "open" : "closed"}</button>{s.body}</p>
}));
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main>{s.rows.map(row=><li><b>{row.name}</b><Note body={row.body}/></li>)}
        {s.cards.map(entry=><section>{entry.card}</section>)}</main>
}));
"#;

#[tokio::test]
async fn a_page_whose_parts_the_browser_draws_keeps_every_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", OPENING)];
    let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
    for (n, name) in [(10, "root"), (20, "another instance")] {
        let app = match name {
            "root" => root_instance(&mut owner, space, &lock, n).await,
            _ => instance(&mut owner, space, &lock, n, &[]).await,
        };
        call(&mut owner, app, "add", n + 1, text("text", "body one")).await;
        // Without `parts`, the server draws the parts of an instance that is not
        // the root of its space.
        for opens in [&["base"][..], &["base", "parts"]] {
            let mut sent = vec![];
            for features in [opens.to_vec(), [opens, &["drawn-parts"]].concat()] {
                let title = format!("{name} {features:?}");
                let (tab, first) = Tab::open_as(&server, &features, &title, app, &lock).await;
                assert_eq!(times(&first, "name one"), 1, "{title}");
                let drawn = times(&first, "body one") == 1;
                assert_eq!(drawn, name != "root" && opens.len() == 1, "{title}");
                sent.push(times(&tab.first, "body one"));
            }
            assert!(sent[1] > 0, "{name} {opens:?}");
            if opens.len() == 2 {
                assert_eq!(sent[0], sent[1], "{name}");
            }
        }
    }
    server.stop().await;
}
