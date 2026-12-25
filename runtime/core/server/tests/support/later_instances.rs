//! A page with a text editor follows an instance that a handler sets later.

use super::{
    instance_bindings::{instance, pattern, space_for_root, text},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_protocol::argument::Argument;

const CARD: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;

const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card; rows:Default<{card:Card}[],[]>; step:Default<string,"new">; body:Default<Text,"">};
const take = handler<{card:Card},State>(({card},s)=>{ s.card = card; s.rows.push({card}); s.step = "taken"; });
const Page = pattern((s:PatternState<State>)=>({
    take:take(s),
    [UI]:<main><cf-code-editor $value={s.body}/><p>{s.step}</p>BODY</main>
}));
export default Page;
"#;

/// Reads a text of an instance that did not exist for the page when it was made.
async fn reads_later(body: &str) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let source = pattern(&mut owner, space, CARD, 2).await;
    let card = instance(&mut owner, space, &source, 3, &[("title", text("Ann"))]).await;
    let page = pattern(&mut owner, space, &PAGE.replace("BODY", body), 5).await;
    let app = instance(&mut owner, space, &page, 6, &[]).await;
    let named = vec![("card", Argument::Handle(card.1))];
    call(&mut owner, app, "take", 7, named).await;
    let (_tab, first) = Tab::open(&server, "taken", app, &page).await;
    assert!(paints(&first, "taken"));
    assert!(paints(&first, "Ann"));
    server.stop().await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_an_instance_that_a_field_names_later() {
    reads_later("<b>{s.card?.title}</b>").await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_an_instance_that_a_row_names_later() {
    reads_later("{s.rows.map((r)=><b>{r.card.title}</b>)}").await;
}
