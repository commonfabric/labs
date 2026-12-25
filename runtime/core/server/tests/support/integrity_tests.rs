//! `hasIntegrity` in a view and in a handler (LANG-91, LABEL-92).

use super::{
    instance_bindings::{instance, save_with},
    part_lookups::{Tab, call, paints, send},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// Only a field that is declared as written by the current user keeps its author.
/// Both fields of a line are, and of a note only the text.
const PAGE: &str = r#"
import {pattern,handler,hasIntegrity,UI,type PatternState,type Default,type Confidential,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Private = Confidential<Default<string,"secret">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface Note {text:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>;tag:string}
interface Line {text:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>;tag:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>}
type State = {
    mine:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof write>>;
    fixed:Default<string,"">;
    secret:Private;
    notes:Default<Note[],[]>;
    lines:Default<Line[],[]>;
    verdict:Default<string,"no verdict">;
};
const write = handler<{text:string},Pick<State,"mine"|"fixed">>(({text},s)=>{s.mine=text;s.fixed="fixed";});
const add = handler<{text:string;tag:string},Pick<State,"notes"|"lines">>(({text,tag},s)=>{s.notes.push({text,tag});s.lines.push({text,tag});});
const judge = handler<void,Pick<State,"mine"|"verdict">>((_,s)=>{s.verdict=hasIntegrity<Author>(s.mine)?"signed verdict":"open verdict";});
const leak = handler<void,Pick<State,"secret"|"verdict">>((_,s)=>{s.verdict=hasIntegrity<Author>(s.secret)?"signed secret":"open secret";});
export const Page = pattern((s:PatternState<State>)=>{
    const record = hasIntegrity<Author>({a:{b:s.mine}});
    const mixed = hasIntegrity<Author>({a:{b:s.mine,c:s.fixed}});
    return {
    write:write(s),add:add(s),judge:judge(s),leak:leak(s),
    [UI]:<main>
        <p>{hasIntegrity<Author>(s.mine) ? "mine signed" : "mine open"}</p>
        <p>{record ? "record signed" : "record open"}</p>
        <p>{mixed ? "mixed signed" : "mixed open"}</p>
        <p>{hasIntegrity<Author>(s.fixed) ? "fixed signed" : "fixed open"}</p>
        {s.notes.map(note=><p>{hasIntegrity<Author>(note) ? "note signed" : "note open"}</p>)}
        {s.notes.map(note=><p>{hasIntegrity<Author>(note.text) ? "text signed" : "text open"}</p>)}
        {s.lines.map(line=><p>{hasIntegrity<Author>(line) ? "line signed" : "line open"}</p>)}
        <b>{s.verdict}</b>
    </main>
    };
});
export default Page;
"#;

fn texts(values: &[(&'static str, &str)]) -> Vec<(&'static str, Argument)> {
    let argument = |&(name, value): &(&'static str, &str)| (name, Argument::Text(value.into()));
    values.iter().map(argument).collect()
}

#[tokio::test]
async fn a_page_tells_what_its_viewer_wrote_from_other_values() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([100; 32])).unwrap();
    let lock = save_with(&mut owner, space, PAGE, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "write", 3, texts(&[("text", "hello")])).await;
    let note = texts(&[("text", "first"), ("tag", "one")]);
    call(&mut owner, app, "add", 4, note).await;
    call(&mut owner, app, "judge", 6, vec![]).await;
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    for text in [
        "mine signed",
        "record signed",
        "mixed open",
        "fixed open",
        "note open",
        "text signed",
        "line signed",
        "signed verdict",
    ] {
        assert!(paints(&shown, text), "{text}");
    }
}

/// Whether a private value has the integrity is as private as the value.
#[tokio::test]
async fn a_test_of_a_private_value_is_not_written_to_a_public_field() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([100; 32])).unwrap();
    let lock = save_with(&mut owner, space, PAGE, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let refusal = send(&mut owner, app, "leak", 3, vec![]).await;
    assert_eq!(refusal, Some(ReasonClass::Policy));
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    assert!(paints(&shown, "no verdict"));
}

/// The board has the lines of everybody. `listWithSkip` leaves out the rows that
/// a viewer may not read, and not those that `hasIntegrity` tells apart.
const BOARD: &str = r#"
import {pattern,handler,hasIntegrity,listWithSkip,UI,type PatternState,type AllowListingSkip,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
interface Line {text:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>}
type State = {lines:AllowListingSkip<Line[]>};
const add = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<main>
        {s.lines.filter(line=>hasIntegrity<Author>(line)).map(line=><p>{`mine ${line.text}`}</p>)}
        {s.lines.filter(line=>!hasIntegrity<Author>(line.text)).map(line=><p>{`other ${line.text}`}</p>)}
        {listWithSkip(s.lines).map(line=><p>{hasIntegrity<Author>(line.text) ? `yes ${line.text}` : `no ${line.text}`}</p>)}
    </main>
}));
export default Page;
"#;

#[tokio::test]
async fn each_viewer_finds_the_rows_that_they_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([100; 32])).unwrap();
    let lock = save_with(&mut owner, space, BOARD, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 3, grant).await;
    let mut other = server.connect(2).await;
    call(&mut owner, app, "add", 4, texts(&[("text", "first")])).await;
    call(&mut other, app, "add", 5, texts(&[("text", "second")])).await;
    for (viewer, own, foreign) in [(1, "first", "second"), (2, "second", "first")] {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        let (_, shown) = Tab::show(socket, "Page", app, &lock).await;
        for (text, shows) in [
            (format!("mine {own}"), true),
            (format!("other {foreign}"), true),
            (format!("yes {own}"), true),
            (format!("no {foreign}"), true),
            (format!("mine {foreign}"), false),
            (format!("other {own}"), false),
            (format!("yes {foreign}"), false),
        ] {
            assert_eq!(paints(&shown, &text), shows, "{viewer}: {text}");
        }
    }
}

/// An optional field without a value needs no author. A row counts by the values
/// that it has.
#[tokio::test]
async fn an_empty_optional_field_needs_no_claim() {
    let line = "interface Line {text:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>}";
    let two = r#"
type Writers = readonly [typeof add,typeof full];
type Written = AuthoredByCurrentUser<WriteAuthorizedBy<string,Writers>>;
interface Line {text:Written;note?:Written}"#;
    let full = r#"
const full = handler<{text:string},State>(({text},s)=>{s.lines.push({text,note:text});});
export const Page"#;
    assert!(BOARD.contains(line));
    let source = BOARD
        .replace(line, two)
        .replace("export const Page", full)
        .replace("add:add(s),", "add:add(s),full:full(s),");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([100; 32])).unwrap();
    let lock = save_with(&mut owner, space, &source, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "add", 3, texts(&[("text", "short")])).await;
    call(&mut owner, app, "full", 4, texts(&[("text", "long")])).await;
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    for (text, shows) in [
        ("mine long", true),
        ("yes long", true),
        ("mine short", true),
        ("yes short", true),
    ] {
        assert_eq!(paints(&shown, text), shows, "{text}");
    }
}

/// A row in which nobody wrote anything belongs to no viewer.
#[tokio::test]
async fn a_row_without_any_value_has_no_claim() {
    const LINES: &str = r#"
import {pattern,handler,hasIntegrity,UI,type PatternState,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Written = AuthoredByCurrentUser<WriteAuthorizedBy<string,readonly [typeof first,typeof second,typeof blank]>>;
interface Line {text?:Written;note?:Written}
type State = {lines:Line[]};
const first = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
const second = handler<{text:string},State>(({text},s)=>{s.lines.push({note:text});});
const blank = handler<void,State>((_,s)=>{s.lines.push({});});
export const Page = pattern((s:PatternState<State>)=>({
    first:first(s),second:second(s),blank:blank(s),
    [UI]:<main>{s.lines.map(line=><p>{`${hasIntegrity<Author>(line) ? "mine" : "other"} ${line.text ?? line.note ?? "blank"}`}</p>)}</main>
}));
export default Page;
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = PlanLock::new(hex::encode([100; 32])).unwrap();
    let lock = save_with(&mut owner, space, LINES, 1, lock).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "first", 3, texts(&[("text", "one")])).await;
    call(&mut owner, app, "second", 4, texts(&[("text", "two")])).await;
    call(&mut owner, app, "blank", 5, vec![]).await;
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    for text in ["mine one", "mine two", "other blank"] {
        assert!(paints(&shown, text), "{text}");
    }
}
