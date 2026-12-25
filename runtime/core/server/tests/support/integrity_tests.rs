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
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s),add:add(s),judge:judge(s),leak:leak(s),
    [UI]:<main>
        <p>{hasIntegrity<Author>(s.mine) ? "mine signed" : "mine open"}</p>
        <p>{hasIntegrity<Author>({a:{b:s.mine}}) ? "record signed" : "record open"}</p>
        <p>{hasIntegrity<Author>({a:{b:s.mine,c:s.fixed}}) ? "mixed signed" : "mixed open"}</p>
        <p>{hasIntegrity<Author>(s.fixed) ? "fixed signed" : "fixed open"}</p>
        {s.notes.map(note=><p>{hasIntegrity<Author>(note) ? "note signed" : "note open"}</p>)}
        {s.notes.map(note=><p>{hasIntegrity<Author>(note.text) ? "text signed" : "text open"}</p>)}
        {s.lines.map(line=><p>{hasIntegrity<Author>(line) ? "line signed" : "line open"}</p>)}
        <b>{s.verdict}</b>
    </main>
}));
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
