//! Pages with parts that cannot be drawn (CLIENT-41).

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_protocol::argument::Argument;

const UNAVAILABLE: &str = "This item is not available.";

/// A page with parts that store data. `Stored` has a field of its own, and
/// `Writer` has a button that writes a field of the page.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSpace,type PerUser} from "@commonfabric/pattern-language";
type Count = {count:SCOPE<Default<number,0>>};
const press = handler<{},Count>((_,s)=>{s.count+=1;});
const Named = pattern((s:PatternState<{name:string}>)=>({[UI]:<i>{s.name}</i>}));
const Stored = pattern((s:PatternState<Count>)=>({[UI]:<p>count {s.count}</p>}));
const Writer = pattern((s:PatternState<Count>)=>({[UI]:<button onClick={press(s)}>count {s.count}</button>}));
const Around = pattern((_:PatternState<{}>)=>({[UI]:<section><b>around</b><Stored/></section>}));
type State = Count & {title:Default<string,"first title">; rows:Default<{text:string}[],[{text:"one"},{text:"two"}]>;SHOWN};
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    rename:rename(s),
    [UI]: <main>
        <h1>{s.title}</h1><Named name="beside"/><Stored/><Writer count={s.count}/><Around/>
        {s.rows.map(row=><li><Named name={row.text}/><Stored/></li>)}INSTANCES
    </main>
}));
"#;

/// The browser composes a page from the plans of its parts. If the page can
/// show instances, the server draws the parts.
#[tokio::test]
async fn a_part_that_cannot_be_drawn_leaves_the_rest_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let field = "cards:Default<{card:InstanceRef<{title:string}>}[],[]>";
    let places = "{s.cards.map(entry=><section>{entry.card}</section>)}";
    let mut pages = vec![];
    for scope in ["PerUser", "PerSpace"] {
        for (field, places) in [("", ""), (field, places)] {
            let n = 2 * pages.len() as u8 + 1;
            let source = PAGE
                .replace("SCOPE", scope)
                .replace("SHOWN", field)
                .replace("INSTANCES", places);
            let lock = pattern(&mut owner, space, &source, n).await;
            let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
            pages.push((format!("{scope} {field}"), app, lock));
        }
    }
    for (n, (page, app, lock)) in pages.into_iter().enumerate() {
        let (mut tab, first) = Tab::open(&server, &page, app, &lock).await;
        for text in ["first title", "beside", "around", "one", "two"] {
            assert_eq!(times(&first, text), 1, "{page}: {text}");
        }
        // `Stored` stands alone, in `Around` and in both rows. Only the server
        // can draw `Writer`.
        let drawn = usize::from(page.contains("cards"));
        assert_eq!(times(&first, "count "), drawn, "{page}: {first:?}");
        assert_eq!(times(&first, UNAVAILABLE), 5 - drawn, "{page}: {first:?}");
        // The page follows a change, and an unchanged text is not sent again.
        let title = vec![("title", Argument::Text("second title".into()))];
        call(&mut owner, app, "rename", 90 + n as u8, title).await;
        let update = tab.follow(&page, vec!["second title"]).await;
        assert_eq!(times(&update, UNAVAILABLE), 0, "{page}");
    }
    server.stop().await;
}
