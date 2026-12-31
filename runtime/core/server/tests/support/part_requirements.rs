//! The policies of a part, which its own plan decides and not the plan of its
//! page.

use super::{
    instance_bindings::{address, instance, open_view, root_instance, save_with},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// What the page and its parts share. The viewer writes `text`, so it has
/// their authorship and no other integrity.
const SHARED: &str = r#"
import {pattern,handler,UI,type JSX,type PatternState,type PatternRef,type InstanceRef,type Verb,type Default,type Confidential,type RequiresIntegrity,type AuthoredByCurrentUser,type WriteAuthorizedBy,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Given = {text:string;secret:string};
type Kind = PatternRef<Given,{[UI]:JSX.Element}>;
type Private = Confidential<Default<string,"secret">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Hidden = Confidential<Default<{text:string}[],[]>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Subject = readonly [{kind:"represents-principal";subject:CurrentPrincipal}];
"#;

/// The page of `parts`, which also shows each part that another program adds.
fn page(parts: &str, added: &str) -> String {
    format!(
        r#"{SHARED}
const Mine = pattern((s:PatternState<{{text:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<p>{{`mine ${{s.text}}`}}</p>}}));
const Subjects = pattern((s:PatternState<{{text:RequiresIntegrity<string,Subject>}}>)=>({{[UI]:<p><i>subject stays</i>{{`subject ${{s.text}}`}}</p>}}));
type State = {{
    text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"empty">,typeof write>>;
    secret:Private;
    note:RequiresIntegrity<Default<string,"">,Author>;
    kinds:Default<{{kind:Kind}}[],[]>;
    hidden:Hidden;
}};
const write = handler<{{text:string}},Pick<State,"text">>(({{text}},s)=>{{s.text=text;}});
const add = handler<{{kind:Kind}},Pick<State,"kinds">>(({{kind}},s)=>{{s.kinds.push({{kind}});}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s), add:add(s),
    [UI]:<main><b>{{`page ${{s.text}} ${{s.hidden.length}}`}}</b>{parts}{added}</main>
}}));
export default Page;"#
    )
}

const ADDED: &str = "{s.kinds.map(row=><row.kind text={s.text} secret={s.secret}/>)}";

/// A program that adds its part to the page.
pub(super) fn adder(input: &str, content: &str) -> String {
    format!(
        "{SHARED}
const Part = pattern((s:PatternState<{input}>)=>({{[UI]:<p>{content}</p>}}));
type State = {{page:InstanceRef<{{add:Verb<{{kind:Kind}}>}}>}};
const add = handler<{{name:string}},State>((_,s)=>{{s.page.add({{kind:Part.bind({{}})}});}});
export const Page = pattern((s:PatternState<State>)=>({{add:add(s)}}));
export default Page;"
    )
}

pub(super) fn lineage(n: u8) -> PlanLock {
    PlanLock::new(hex::encode([100 + n; 32])).unwrap()
}

pub(super) fn text(name: &'static str, value: &str) -> Vec<(&'static str, Argument)> {
    vec![(name, Argument::Text(value.into()))]
}

/// The author of a program chooses the numbers of its policies and lists. The
/// parts here use the numbers that the page has for other ones. A list with the
/// label of the page's list would show a hidden one, or hide a public one. A value
/// above the ceiling of its place is not sent, and the rest of its part stays.
#[tokio::test]
async fn a_part_of_another_program_keeps_its_own_policies() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = save_with(&mut owner, space, &page("", ADDED), 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "write", 3, text("text", "written")).await;

    let requires = |policy| format!("{{text:RequiresIntegrity<string,{policy}>;secret:string}}");
    let public = |name, content| {
        format!(
            "<cf-cfc-render-boundary maxConfidentiality={{[]}}>{content}</cf-cfc-render-boundary><i>{{`beside {name} ${{s.text}}`}}</i>"
        )
    };
    let requirement = ("entry#Part.text:requirement", "entry#Page.note:requirement");
    let ceiling = ("render:public", "entry#Page.secret:floor");
    let parts = [
        (
            requires("Author"),
            "{`author ${s.text}`}".into(),
            None,
            None,
        ),
        (
            requires("Subject"),
            "{`subject ${s.text}`}".into(),
            Some(requirement),
            None,
        ),
        (
            "Given".into(),
            public("open", "{`open ${s.text}`}"),
            None,
            None,
        ),
        (
            "Given".into(),
            public("closed", "{`closed ${s.secret}`}"),
            Some(ceiling),
            None,
        ),
        (
            "Given & {own:Default<{text:string}[],[]>}".into(),
            public("one", "{`public list ${s.own.length}`}"),
            None,
            Some(("entry#Part.own", "entry#Page.hidden")),
        ),
        (
            "Given & {own:Hidden}".into(),
            public("two", "{`hidden list ${s.own.length}`}"),
            None,
            Some(("entry#Part.own", "entry#Page.kinds")),
        ),
    ];
    for (n, (input, content, number, list)) in parts.iter().enumerate() {
        let n = 10 * (n as u8 + 1);
        let mut chosen = lineage(n);
        if let Some((own, pages)) = *list {
            let number = lock.relations.active[pages];
            chosen.relations.active.insert(own.into(), number);
            chosen.fields.insert(number, Default::default());
        }
        if let Some((own, pages)) = *number {
            let number = lock.policies.active[pages];
            chosen.policies.active.insert(own.into(), number);
        }
        let saved = save_with(&mut owner, space, &adder(input, content), n, chosen).await;
        if let Some((own, pages)) = *number {
            assert_eq!(saved.policies.active[own], lock.policies.active[pages]);
        }
        if let Some((own, pages)) = *list {
            assert_eq!(saved.relations.active[own], lock.relations.active[pages]);
        }
        let bound = [("page", address(&server, app))];
        let adder = instance(&mut owner, space, &saved, n + 1, &bound).await;
        call(&mut owner, adder, "add", n + 2, text("name", "part")).await;
    }

    let url = format!("ws://{}/ws", server.addr);
    let mut socket = socket::authenticate_url(url, 1).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let sent = open_view(&mut socket, subscription(app.0, app.1, view)).await;
    let sent = sent.encode().unwrap();
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    for (route, bytes) in [("sent", sent), ("shown", shown)] {
        let texts = [
            "page written 0",
            "author written",
            "subject written",
            "open written",
            "beside open written",
            "closed secret",
            "beside closed written",
            "public list 0",
            "hidden list",
        ];
        assert_eq!(
            texts.map(|text| paints(&bytes, text)),
            [true, true, false, true, true, false, true, true, false],
            "{route}"
        );
    }
}

/// The browser composes the parts of the first page, and the server those of the
/// second. A page that shows either one leaves out the same value.
#[tokio::test]
async fn an_unmet_requirement_withholds_only_its_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let outer = format!(
        r#"{SHARED}
type State = {{item:InstanceRef<{{[UI]:JSX.Element}}>}};
export const Page = pattern((s:PatternState<State>)=>({{[UI]:<main><i>Around</i>{{s.item}}</main>}}));"#
    );
    for (n, added) in [(1, ""), (11, ADDED)] {
        let source = page("<Mine text={s.text}/><Subjects text={s.text}/>", added);
        let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call(&mut owner, app, "write", n + 2, text("text", "written")).await;
        let around = save_with(&mut owner, space, &outer, n + 3, lineage(n + 3)).await;
        let bound = [("item", address(&server, app))];
        let shows = instance(&mut owner, space, &around, n + 4, &bound).await;
        for (app, lock, outside) in [(app, &lock, false), (shows, &around, true)] {
            let (_, shown) = Tab::open(&server, "Page", app, lock).await;
            let texts = [
                "Around",
                "page written 0",
                "mine written",
                "subject stays",
                "subject written",
            ];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [outside, true, true, true, false],
                "{added}"
            );
        }
    }
}

/// A note requires its viewer as author, and the page passes it to a part that
/// requires nothing. The part shows it to its author and to nobody else, whether
/// the browser or the server composes the parts.
#[tokio::test]
async fn a_page_passes_no_value_without_its_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let writer = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 9, writer).await;
    let url = format!("ws://{}/ws", server.addr);
    for (n, added) in [(10, ""), (20, ADDED)] {
        let source = format!(
            r#"{SHARED}
const Open = pattern((s:PatternState<{{text:string}}>)=>({{[UI]:<p><i>part stays</i>{{`part ${{s.text}}`}}</p>}}));
type State = {{
    note:RequiresIntegrity<AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof write>>,Author>;
    text:Default<string,"">;
    secret:Private;
    kinds:Default<{{kind:Kind}}[],[]>;
}};
const write = handler<{{text:string}},Pick<State,"note">>(({{text}},s)=>{{s.note=text;}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s),
    [UI]:<main><i>page stays</i><b>{{`page ${{s.note}}`}}</b><Open text={{s.note}}/>{added}</main>
}}));
export default Page;"#
        );
        let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call(&mut owner, app, "write", n + 2, text("text", "written")).await;
        for (viewer, author) in [(1, true), (2, false)] {
            let socket = socket::authenticate_url(url.clone(), viewer).await;
            let (_, shown) = Tab::show(socket, "Page", app, &lock).await;
            let texts = ["page stays", "part stays", "page written", "part written"];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [true, true, author, author],
                "{added} {viewer}"
            );
        }
    }
}

/// Shows what a part that takes `input` gets from a page that shows `given`. `mine`
/// has an author, `sealed`, `kept` and the condition `open` are certified, and
/// `plain` has no integrity.
async fn part_with(input: &str, shown: &str, given: &str, texts: &[&str]) -> Vec<bool> {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = format!(
        r#"{SHARED}
import {{type AddIntegrity}} from "@commonfabric/pattern-language";
type Review = readonly [{{type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"review"}}];
const Part = pattern((s:PatternState<{{{input}}}>)=>({{[UI]:<p>{{`has ${{{shown}}}`}}</p>}}));
type State = {{
    mine:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof write>>;
    sealed:AddIntegrity<Default<string,"">,"review">;
    kept:AddIntegrity<Default<string[],[]>,"review">;
    open:AddIntegrity<Default<boolean,false>,"review">;
    plain:Default<string,"plain">;
}};
const write = handler<{{text:string}},Pick<State,"mine"|"sealed"|"kept"|"open">>(({{text}},s)=>{{
    s.mine=text; s.sealed="sealed"; s.kept=["one","two"]; s.open=true;
}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s),
    [UI]:<main><b>page</b>{given}</main>
}}));
export default Page;"#
    );
    let lock = save_with(&mut owner, space, &source, 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "write", 3, text("text", "written")).await;
    let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
    texts.iter().map(|text| paints(&shown, text)).collect()
}

/// A list that the view makes carries no certificate, also where each text in
/// it has one, because the existence of the page's row has none. The rule for a
/// list with a text that is not certified is LABEL-90.
#[tokio::test]
async fn a_required_list_is_shown_only_if_the_whole_list_is_certified() {
    for (input, given, expected) in [
        ("string[]", "s.open ? [s.plain] : []", true),
        ("RequiresIntegrity<string[],Review>", "s.kept", true),
        ("RequiresIntegrity<string,Review>[]", "s.kept", true),
        ("RequiresIntegrity<string[],Review>", "[s.sealed]", false),
        (
            "RequiresIntegrity<string[],Review>",
            "[s.sealed,s.plain]",
            false,
        ),
        (
            "RequiresIntegrity<string,Review>[]",
            "[s.sealed,s.plain]",
            false,
        ),
    ] {
        let input = format!("texts:{input}");
        let given = format!("<Part texts={{{given}}}/>");
        let shown = part_with(&input, r#"s.texts.join(",")"#, &given, &["page", "has "]).await;
        assert_eq!(shown, [true, expected], "{input} {given}");
    }
}

/// A page that shows one part for each text leaves out only those whose text
/// lacks the claim.
#[tokio::test]
async fn a_part_for_each_text_needs_the_integrity_of_its_own_text() {
    for (claim, with, shown) in [
        ("Author", "s.mine", "has written"),
        ("Review", "s.sealed", "has sealed"),
    ] {
        let given = format!("{{[{with},s.plain].map(text=><Part text={{text}}/>)}}");
        let texts = ["page", shown, "has plain"];
        let input = format!("text:RequiresIntegrity<string,{claim}>");
        let shown = part_with(&input, "s.text", &given, &texts).await;
        assert_eq!(shown, [true, true, false], "{claim}");
    }
}

/// Each of two people writes a row, and a text requires its viewer as author. The
/// other person's text is withheld alone, whether the list permits `skip` or not.
#[tokio::test]
async fn a_row_of_another_author_withholds_only_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let writer = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 9, writer).await;
    let url = format!("ws://{}/ws", server.addr);
    let mut other = socket::authenticate_url(url.clone(), 2).await;
    let rows = [
        "s.items",
        "s.items.filter(item=>item.open)",
        "listWithSkip(s.items)",
        "listWithSkip(s.items).filter(item=>item.open)",
    ];
    for (n, rows) in rows.into_iter().enumerate() {
        let n = 10 * (n as u8 + 1);
        let source = format!(
            r#"{SHARED}
import {{type AllowListingSkip,listWithSkip}} from "@commonfabric/pattern-language";
interface Item {{text:RequiresIntegrity<AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof write>>,Author>;by:string;open:boolean}}
type State = {{items:AllowListingSkip<Default<Item[],[]>>}};
const write = handler<{{text:string;by:string}},State>(({{text,by}},s)=>{{s.items.push({{text,by,open:true}});}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s),
    [UI]:<main><b>page</b>{{{rows}.map(item=><p><i>{{item.by}}</i>{{item.text}}</p>)}}</main>
}}));
export default Page;"#
        );
        let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        for (n, socket, words, by) in [
            (n + 2, &mut owner, "from one", "first person"),
            (n + 3, &mut other, "from two", "second person"),
        ] {
            let mut row = text("text", words);
            row.extend(text("by", by));
            call(socket, app, "write", n, row).await;
        }
        for (viewer, own, foreign) in [(1, "from one", "from two"), (2, "from two", "from one")] {
            let socket = socket::authenticate_url(url.clone(), viewer).await;
            let (_, shown) = Tab::show(socket, "Page", app, &lock).await;
            let texts = ["page", "first person", "second person", own, foreign];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [true, true, true, true, false],
                "{rows} {viewer}"
            );
        }
    }
}

/// The default of a field has no author. The queue of a space draws the page of its
/// root and sent the stored row, which cannot leave out one value. The directory
/// draws the page of another instance.
#[tokio::test]
async fn a_page_opens_without_the_evidence_that_a_field_requires() {
    let fields = [
        ("a shared field", "Certified", ""),
        ("a personal field", "PerUser<Certified>", ""),
        (
            "an editor",
            "Certified",
            "<cf-code-editor $value={s.body}/>",
        ),
    ];
    for (name, field, editor) in fields {
        let source = format!(
            r#"{SHARED}
import {{type PerUser,type Text}} from "@commonfabric/pattern-language";
type Certified = RequiresIntegrity<Default<string,"none">,Author>;
type State = {{
    text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"empty">,typeof write>>;
    note:{field};
    body:Default<Text,"">;
}};
const write = handler<{{text:string}},Pick<State,"text">>(({{text}},s)=>{{s.text=text;}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s),
    [UI]:<main><b>{{`page ${{s.text}}`}}</b>{editor}</main>
}}));
export default Page;"#
        );
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source.as_str())];
        let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
        let root = root_instance(&mut owner, space, &lock, 10).await;
        let other = instance(&mut owner, space, &lock, 20, &[]).await;
        for (n, page, app) in [(11, "root", root), (21, "another instance", other)] {
            let page = format!("{name}, {page}");
            let (mut tab, first) = Tab::open(&server, &page, app, &lock).await;
            assert!(paints(&first, "page empty"), "{page}");
            call(&mut owner, app, "write", n, text("text", "written")).await;
            tab.follow(&page, vec!["page written"]).await;
            let (_, again) = Tab::open(&server, &page, app, &lock).await;
            assert!(paints(&again, "page written"), "{page}");
        }
        server.stop().await;
    }
}
