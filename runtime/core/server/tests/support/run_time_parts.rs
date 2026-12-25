//! A page that shows a part of another program, which it got through a verb.

use super::{
    instance_bindings::{instance, pattern},
    part_lookups::{Tab, call, times},
    *,
};

/// Gives its first item to each part that it was sent.
const PAGE: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type Default} from "@commonfabric/pattern-language";
interface Item {text:string;hidden:string}
type Kind = PatternRef<{item?:Item},{[UI]:JSX.Element}>;
type State = {items:Default<Item[],[{text:"open",hidden:"secret"}]>;kinds:Default<{kind:Kind}[],[]>};
const add = handler<{kind:Kind},State>(({kind},s)=>{s.kinds.push({kind});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), items:s.items,
    [UI]:<main><h1>page</h1>{s.kinds.map(row=><row.kind item={s.items.at(0)}/>)}</main>
}));
"#;

/// Sends the page a part that shows the text of an item. `FIELDS` declares the
/// items, which this program stores too.
const SENDER: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default} from "@commonfabric/pattern-language";
interface Item {FIELDS}
type Given = {item?:Item};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
export const Part = pattern((s:PatternState<Given>)=>({[UI]:<p><b>part</b>{s.item?.text ?? "none"}</p>}));
type State = {items:Default<Item[],[]>;page:InstanceRef<{add:Verb<{kind:Kind}>}>};
const send = handler<void,State>((_,s)=>{s.page.add({kind:Part.bind({})});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s),items:s.items}));
"#;

/// The numbers of the fields and relations of a plan have a meaning only in its
/// own program. The page's `hidden` can have the number of the part's `text`.
///
/// The page of the first case gives its parts no item. It shows that the part
/// arrives and is drawn.
#[tokio::test]
async fn a_part_of_another_program_shows_no_other_field_of_the_page() {
    let nothing = PAGE.replace("s.items.at(0)", "undefined");
    let same = "text:string;hidden:string";
    let swapped = "hidden:string;text:string";
    let cases = [(nothing.as_str(), same), (PAGE, same), (PAGE, swapped)];
    for (n, (source, fields)) in cases.into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 60 + n as u8).await;
        let (mut owner, space) = setup(&server).await;
        let page = pattern(&mut owner, space, source, 20).await;
        let sender = pattern(&mut owner, space, &SENDER.replace("FIELDS", fields), 21).await;
        let app = instance(&mut owner, space, &page, 22, &[]).await;
        let bound = [("page", Value::Ref(app.1))];
        let other = instance(&mut owner, space, &sender, 23, &bound).await;
        call(&mut owner, other, "send", 24, vec![]).await;

        let (_, render) = Tab::open(&server, fields, app, &page).await;
        let shown = ["page", "part", "open", "secret", "none"].map(|text| times(&render, text));
        eprintln!("{fields}: {shown:?}");
        assert_eq!(shown[0], 1, "{fields}");
        assert_eq!(shown[3], 0, "{fields}: {shown:?}");
        if n == 0 {
            assert_eq!([shown[1], shown[4]], [1, 1], "{shown:?}");
        }
    }
}
