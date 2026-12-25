//! The policies of a part, which its own plan decides and not the plan of its
//! page.

use super::{
    instance_bindings::{address, instance, open_view, save_with},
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
type Author = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Subject = readonly [{kind:"represents-principal";subject:CurrentPrincipal}];
"#;

/// The page of `parts`, which also shows each part that another program adds.
fn page(parts: &str, added: &str) -> String {
    format!(
        r#"{SHARED}
const Mine = pattern((s:PatternState<{{text:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<p>{{`mine ${{s.text}}`}}</p>}}));
const Subjects = pattern((s:PatternState<{{text:RequiresIntegrity<string,Subject>}}>)=>({{[UI]:<p>{{`subject ${{s.text}}`}}</p>}}));
const Supplied = pattern((s:PatternState<{{text?:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<p>{{`given ${{s.text ?? "none"}}`}}</p>}}));
const Omitted = pattern((s:PatternState<{{text?:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<p>{{`omitted ${{s.text ?? "none"}}`}}</p>}}));
const Listed = pattern((s:PatternState<{{words?:RequiresIntegrity<string[],Author>}}>)=>({{[UI]:<ul><li>listed</li>{{s.words!==undefined && s.words.map(word=><li>{{word}}</li>)}}</ul>}}));
const Outer = pattern((s:PatternState<{{text?:RequiresIntegrity<string,Author>}}>)=>({{[UI]:<section><p>{{`outer ${{s.text ?? "none"}}`}}</p><Supplied text={{s.text}}/></section>}}));
type State = {{
    text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"empty">,typeof write>>;
    secret:Private;
    note:RequiresIntegrity<Default<string,"">,Author>;
    blank?:string;
    kinds:Default<{{kind:Kind}}[],[]>;
}};
const write = handler<{{text:string}},Pick<State,"text">>(({{text}},s)=>{{s.text=text;}});
const add = handler<{{kind:Kind}},Pick<State,"kinds">>(({{kind}},s)=>{{s.kinds.push({{kind}});}});
export const Page = pattern((s:PatternState<State>)=>({{
    write:write(s), add:add(s),
    [UI]:<main><b>{{`page ${{s.text}}`}}</b>{parts}{added}</main>
}}));
export default Page;"#
    )
}

const ADDED: &str = "{s.kinds.map(row=><row.kind text={s.text} secret={s.secret}/>)}";

/// A program that adds its part to the page.
fn adder(input: &str, content: &str) -> String {
    format!(
        "{SHARED}
const Part = pattern((s:PatternState<{input}>)=>({{[UI]:<p>{content}</p>}}));
type State = {{page:InstanceRef<{{add:Verb<{{kind:Kind}}>}}>}};
const add = handler<{{name:string}},State>((_,s)=>{{s.page.add({{kind:Part.bind({{}})}});}});
export const Page = pattern((s:PatternState<State>)=>({{add:add(s)}}));
export default Page;"
    )
}

fn lineage(n: u8) -> PlanLock {
    PlanLock::new(hex::encode([100 + n; 32])).unwrap()
}

fn text(name: &'static str, value: &str) -> Vec<(&'static str, Argument)> {
    vec![(name, Argument::Text(value.into()))]
}

/// The author of a program chooses the numbers of its policies. The parts here
/// use the numbers that the page has for weaker ones.
#[tokio::test]
async fn a_part_of_another_program_keeps_its_own_policies() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = save_with(&mut owner, space, &page("", ADDED), 1, lineage(1)).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    call(&mut owner, app, "write", 3, text("text", "written")).await;

    let requires = |policy| format!("{{text:RequiresIntegrity<string,{policy}>;secret:string}}");
    let public = |content| {
        format!(
            "<cf-cfc-render-boundary maxConfidentiality={{[]}}>{content}</cf-cfc-render-boundary>"
        )
    };
    let requirement = ("entry#Part.text:requirement", "entry#Page.note:requirement");
    let ceiling = ("render:public", "entry#Page.secret:floor");
    let parts = [
        (requires("Author"), "{`author ${s.text}`}".into(), None),
        (
            requires("Subject"),
            "{`subject ${s.text}`}".into(),
            Some(requirement),
        ),
        ("Given".into(), public("{`open ${s.text}`}"), None),
        (
            "Given".into(),
            public("{`closed ${s.secret}`}"),
            Some(ceiling),
        ),
    ];
    for (n, (input, content, number)) in parts.iter().enumerate() {
        let n = 10 * (n as u8 + 1);
        let mut chosen = lineage(n);
        if let Some((own, pages)) = *number {
            let number = lock.policies.active[pages];
            chosen.policies.active.insert(own.into(), number);
        }
        let saved = save_with(&mut owner, space, &adder(input, content), n, chosen).await;
        if let Some((own, pages)) = *number {
            assert_eq!(saved.policies.active[own], lock.policies.active[pages]);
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
            "page written",
            "author written",
            "subject written",
            "open written",
            "closed secret",
        ];
        assert_eq!(
            texts.map(|text| paints(&bytes, text)),
            [true, true, false, true, false],
            "{route}"
        );
    }
}

/// The browser composes the parts of the first page, and the server those of the
/// second. A page that shows either one leaves out the same part of it.
#[tokio::test]
async fn an_unmet_requirement_empties_only_its_part() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let outer = format!(
        r#"{SHARED}
type State = {{item:InstanceRef<{{[UI]:JSX.Element}}>}};
export const Page = pattern((s:PatternState<State>)=>({{[UI]:<main><i>Around</i>{{s.item}}</main>}}));"#
    );
    for (n, added) in [(1, ""), (11, ADDED)] {
        let parts = "<Mine text={s.text}/><Subjects text={s.text}/><Supplied text={s.text}/>\
            <Omitted/><Listed/><Outer/>";
        let source = page(parts, added);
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
                "page written",
                "mine written",
                "subject written",
                "given written",
                "omitted none",
                "listed",
                "outer none",
                // `Outer` passes its input on, so that part requires something.
                "given none",
            ];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [outside, true, true, false, true, true, true, true, false],
                "{added}"
            );
        }
    }
}

/// A page gives its part a value also where that value is `undefined`. Only an
/// input that the source of the page leaves out needs no integrity.
#[tokio::test]
async fn a_given_undefined_does_not_meet_a_requirement() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let given = [
        "s.blank",
        "undefined",
        r#"s.text==="other" ? s.text : undefined"#,
    ];
    for (n, value) in given.into_iter().enumerate() {
        // The browser composes the first page, and the server the second one.
        for (m, added) in ["", ADDED].into_iter().enumerate() {
            let n = 10 * (2 * n + m) as u8 + 1;
            let parts = format!("<Omitted/><Supplied text={{{value}}}/>");
            let source = page(&parts, added);
            let lock = save_with(&mut owner, space, &source, n, lineage(n)).await;
            let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
            let (_, shown) = Tab::open(&server, "Page", app, &lock).await;
            let texts = ["page empty", "omitted none", "given"];
            assert_eq!(
                texts.map(|text| paints(&shown, text)),
                [true, true, false],
                "{value}, {added}"
            );
        }
    }
}
