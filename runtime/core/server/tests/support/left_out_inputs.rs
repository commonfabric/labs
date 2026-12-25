//! Pages that leave out optional inputs of the parts that they name.

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_protocol::argument::Argument;

/// Each part reads an input that the page does not give it.
const PAGE: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Kind = PatternRef<{},{[UI]:JSX.Element}>;
type State = {title:Default<string,"Rye">;rows:Default<{text:string}[],[{text:"first"},{text:"second"}]>;kinds:Default<{kind:Kind}[],[]>};
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
const Stored = pattern((s:PatternState<{title:string;note?:string}>)=>({[UI]:<p>{s.title}<i>{s.note ?? "no note"}</i></p>}));
const Literal = pattern((s:PatternState<{title:string;note?:string}>)=>({[UI]:<p>{s.title}<i>{s.note ?? "no note"}</i></p>}));
const Given = pattern((s:PatternState<{title:string;note?:string}>)=>({[UI]:<p>{s.title}<i>{s.note ?? "no note"}</i></p>}));
const Inner = pattern((s:PatternState<{title:string;note?:string}>)=>({[UI]:<p>{s.title}<i>{s.note ?? "no note"}</i></p>}));
const Listed = pattern((s:PatternState<{title:string;note?:string}>)=>({[UI]:<p>{s.title}<i>{s.note ?? "no note"}</i></p>}));
const Alone = pattern((s:PatternState<{note?:string}>)=>({[UI]:<p>{s.note ?? "alone"}</p>}));
const Linked = pattern((s:PatternState<{item?:InstanceRef<{title:string}>}>)=>({[UI]:<p>{s.item?.title ?? "no item"}</p>}));
const Words = pattern((s:PatternState<{words?:string[]}>)=>({[UI]:<p>{s.words===undefined ? "no words" : "words"}</p>}));
const Lines = pattern((s:PatternState<{lines?:string[]}>)=>({[UI]:<section>{s.lines===undefined ? <p>no lines</p> : <ul>{s.lines.map(line=><li>{line}</li>)}</ul>}</section>}));
const Outer = pattern((s:PatternState<{note?:string}>)=>({[UI]:<section><Inner title="inner" note={s.note}/></section>}));
export const Page = pattern((s:PatternState<State>)=>({
    rename:rename(s),
    [UI]:<main><h1>page</h1><Stored title={s.title}/><Literal title="literal"/><Given title="given" note="a note"/><Alone/><Words/><Lines/><Outer/>{s.rows.map(row=><Listed title={row.text}/>)}ADDED</main>
}));
export default Page;
"#;

/// The browser composes the parts of the first page, and the server those of the
/// second.
#[tokio::test]
async fn a_part_reads_undefined_for_an_input_that_its_page_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for (n, added) in [(1, ""), (11, "<Linked/>{s.kinds.map(row=><row.kind/>)}")] {
        let source = PAGE.replace("ADDED", added);
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        let (mut tab, render) = Tab::open(&server, "Page", app, &lock).await;
        let texts = [
            "page", "Rye", "literal", "a note", "alone", "no words", "no lines", "inner", "first",
            "second",
        ];
        assert_eq!(texts.map(|text| times(&render, text)), [1; 10], "{added}");
        let linked = usize::from(!added.is_empty());
        assert_eq!(times(&render, "no item"), linked, "{added}");
        // The first two cards, the inner one and the two of the list.
        assert_eq!(times(&render, "no note"), 5, "{added}");
        // The part is painted again without the input.
        let title = vec![("title", Argument::Text("Caraway".into()))];
        call(&mut owner, app, "rename", n + 2, title).await;
        tab.follow("the changed title", vec!["Caraway"]).await;
    }
}

/// The three parts have an optional input that has to come from their viewer.
/// The page leaves it out twice, and gives the third part a text that nobody
/// wrote.
const REQUIRED: &str = r#"
import {pattern,UI,type JSX,type PatternState,type PatternRef,type Default,type RequiresIntegrity,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Given = {title:string;proven?:RequiresIntegrity<string,Author>};
type Kind = PatternRef<{},{[UI]:JSX.Element}>;
type State = {title:Default<string,"Rye">;claim:Default<string,"claimed">;kinds:Default<{kind:Kind}[],[]>};
const Unread = pattern((s:PatternState<Given>)=>({[UI]:<p>{`unread ${s.title}`}</p>}));
const Read = pattern((s:PatternState<Given>)=>({[UI]:<p>{`read ${s.title}`}<i>{s.proven ?? "nothing"}</i></p>}));
const Unproven = pattern((s:PatternState<Given>)=>({[UI]:<p>{s.title}<i>{s.proven ?? "fallback"}</i></p>}));
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main><h1>page</h1><Unread title={s.title}/><Read title={s.title}/><Unproven title={s.title} proven={s.claim}/>ADDED</main>
}));
export default Page;
"#;

/// A requirement is about a value. An input that is left out has none.
#[tokio::test]
async fn a_left_out_input_needs_no_evidence_and_an_unproven_one_stays_withheld() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 98).await;
    let (mut owner, space) = setup(&server).await;
    for (n, added) in [(1, ""), (11, "{s.kinds.map(row=><row.kind/>)}")] {
        let source = REQUIRED.replace("ADDED", added);
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        let (_, render) = Tab::open(&server, "Page", app, &lock).await;
        let texts = ["page", "unread Rye", "read Rye", "nothing"];
        // "unread Rye" contains "read Rye".
        assert_eq!(
            texts.map(|text| times(&render, text)),
            [1, 1, 2, 1],
            "{added}"
        );
        let withheld = ["claimed", "fallback"].map(|text| times(&render, text));
        assert_eq!(withheld, [0, 0], "{added}");
    }
}
