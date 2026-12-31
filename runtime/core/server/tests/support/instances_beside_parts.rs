//! A page that shows an instance beside patterns that it applies. The server
//! draws the patterns, or the browser does. In both cases the texts that only
//! the patterns read are painted (CLIENT-41).

use super::{
    instance_bindings::{instance, pattern, root_instance, text as value},
    part_lookups::{Tab, call, paints},
    part_requirements::text,
    *,
};
use commonfabric_core_protocol::argument::Argument;

const CARD: &str = r#"
import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<b>{s.title}</b>}));
"#;

/// The server draws the patterns if it has the field that `Kept` keeps. The
/// browser draws them if only the tab has it.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession,type PerSpace} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card; text:Default<string,"text 1">; rows:Default<{text:string}[],[{text:"row 1"}]>};
const take = handler<{card:Card},Pick<State,"card">>(({card},s)=>{ s.card = card; });
const write = handler<{text:string},Pick<State,"text"|"rows">>(({text},s)=>{
    s.text = `text ${text}`;
    for (const row of s.rows) row.text = `row ${text}`;
});
const Plain = pattern((s:PatternState<{text:string}>)=>({[UI]:<i>{s.text}</i>}));
const Kept = pattern((s:PatternState<{kept:KEPT<Default<string,"kept">>}>)=>({[UI]:<p>{s.kept}</p>}));
export const Page = pattern((s:PatternState<State>)=>({
    take:take(s), write:write(s),
    [UI]:<main>{s.card}<Kept/><Plain text={s.text}/>{s.rows.map(row=><li><Plain text={row.text}/></li>)}</main>
}));
"#;

#[tokio::test]
async fn a_page_with_an_instance_paints_what_only_its_patterns_read() {
    for scope in ["PerSpace", "PerSession"] {
        // The queue of the space draws its root, and the directory the others.
        for root in [true, false] {
            check(
                &PAGE.replace("KEPT", scope),
                root,
                &format!("{scope}, root: {root}"),
            )
            .await;
        }
    }
}

async fn check(source: &str, root: bool, title: &str) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", source)];
    let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
    let app = if root {
        root_instance(&mut owner, space, &lock, 2).await
    } else {
        instance(&mut owner, space, &lock, 2, &[]).await
    };
    let other = pattern(&mut owner, space, CARD, 3).await;
    let card = instance(&mut owner, space, &other, 4, &[("title", value("Ann"))]).await;
    let card = vec![("card", Argument::Handle(card.1))];
    call(&mut owner, app, "take", 5, card).await;

    let features = ["base", "presence", "parts"];
    let (mut tab, first) = Tab::open_as(&server, &features, title, app, &lock).await;
    for text in ["text 1", "row 1"] {
        assert!(paints(&first, text), "{title}: {text}");
    }
    call(&mut owner, app, "write", 6, text("text", "2")).await;
    tab.follow(title, vec!["text 2", "row 2"]).await;
    let (_, again) = Tab::open_as(&server, &features, title, app, &lock).await;
    for text in ["text 2", "row 2"] {
        assert!(paints(&again, text), "{title}: {text} on a new connection");
    }
    server.stop().await;
}
