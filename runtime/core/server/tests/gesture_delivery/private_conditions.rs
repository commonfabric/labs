//! Elements that take public data only, beside a condition on a private value.
use super::*;

const PAGE: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, guest, handler, members, myRole, pattern, type PatternState,
  type PerSession, type PerSpace, type PerUser, type Principal, UI, type Wish,
} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: READER }]>;
interface State {
  note: SCOPE<Private<Default<string, "">>>;
  names: PerSpace<Default<string[], []>>;
  title: PerSpace<Default<string, "Ada">>;
  items: PerSpace<Default<Item[], []>>;
  absent: PerSpace<Default<Principal[], []>>;
  chosen?: PerSession<Item>;
  WISHED
  notes: SCOPE<Private<Default<Note[], []>>>;
}
interface Item { name: string; hint: Confidential<string, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }]> }
interface Note { text: string }
const shown = (text: string): string => { for (const one of [text]) if (one !== "") return one; return "none"; };
const strict = (text: string): string => { if (text === "other") throw new Error("note"); return "word"; };
const last = (names: readonly string[]): string => { let out = ""; for (const name of names) if (name !== "") out = name; return out; };
interface Contract { inputs: { roster: string }; verbs: { add: { name: string } } }
const Board = guest<Contract>({ document: "./index.html", script: "./guest.js" });
const Team = guest<{ inputs: { roster: string[] }; verbs: {} }>({ document: "./index.html", script: "./guest.js" });
const Plain = guest<{ inputs: {}; verbs: {} }>({ document: "./index.html", script: "./guest.js" });
const write = handler<void, State>((_, s) => { s.note = "secret"; s.notes.push({ text: "private" }); });
const add = handler<void, State>((_, s) => { s.names = [...s.names, "Ada"]; s.items.push({ name: "Ada", hint: "secret" }); });
const clear = handler<void, State>((_, s) => { s.names = []; });
PART
const named = handler<{ name: string }, State>(({ name }, s) => { s.names = [...s.names, name]; });
export default pattern((s: PatternState<State>, { viewer }) => { STATEMENTS return {
  [UI]: <main>
    <button onClick={write(s)}>Write</button>
    <button onClick={add(s)}>Add</button>
    BODY
  </main>,
}; });"#;

/// The person who writes the hints and the shared note.
fn owner() -> String {
    format!("{:?}", socket::key(1).did().to_string())
}

/// `body` can have statements of the pattern before it, up to a `@@`.
fn modules(scope: &str, reader: &str, body: &str) -> std::collections::BTreeMap<String, String> {
    let (statements, body) = body.split_once("@@").unwrap_or(("", body));
    let source = PAGE
        .replace("PART", if body.contains("<Card") { CARD } else { "" })
        .replace("STATEMENTS", statements)
        .replace(
            "WISHED",
            match body.contains("s.wished") {
                true => r#"wished?: Wish<string, "space", "title">;"#,
                false => "",
            },
        )
        .replace("READER", reader)
        .replace("OWNER", &owner())
        .replace("SCOPE", scope)
        .replace("BODY", body);
    [
        ("main.tsx".into(), source),
        ("guest.js".into(), "// Guest SDK".into()),
        ("index.html".into(), "<main></main>".into()),
    ]
    .into()
}

const CARD: &str = r#"const Card = pattern((k: PatternState<{ title: string; note: PerUser<Private<string>> }>) => ({
  [UI]: <section>{k.note !== "" && <b>{k.note}</b>}{k.title !== "" && <Plain />}<i>card</i></section>,
}));"#;

const BOARD: &str = r#"<Board roster={s.names.join(", ")} onAdd={named(s)} />"#;
const COPY: &str = r#"<cf-copy-button text={s.names.join(", ")} />"#;
/// These two get nothing from the page.
const PLAIN: &str = "<Plain />";
const ADA: &str = r#"<cf-copy-button text="Ada" />"#;

/// The elements of a page that hand out what they get.
fn handed(view: &View) -> usize {
    view.all("cf-copy-button").count() + view.all("cf-iframe").count()
}

/// Shows `body` to two people, of whom the first one writes a note.
async fn written(body: &str) -> Harness {
    let plan = compile_modules(modules("PerUser", "CurrentPrincipal", body));
    let mut app = Harness::install(plan, &[1, 2]).await;
    for button in ["Add", "Write"] {
        let result = app.fire(0, click(button)).await;
        assert!(
            matches!(result.outcome, Some(Outcome::Committed { .. })),
            "{body}: {:?}",
            result.outcome
        );
    }
    app
}

/// The page opens in either order, and the element shows the public value. Each
/// person has a note of their own, and the other person does not get it.
#[tokio::test]
async fn an_element_for_public_data_stands_beside_a_condition_on_a_private_value() {
    let note = r#"{s.note !== "" && <b>{s.note}</b>}"#;
    let mut bodies = vec![
        // The private value is computed before the view.
        format!("const word = shown(s.note);@@<b>{{word}}</b>{BOARD}{COPY}"),
        format!(r#"const word = s.note === "" ? "none" : s.note;@@<b>{{word}}</b>{COPY}"#),
        // Each row shows it.
        r#"const word = s.note === "" ? "none" : s.note;@@{s.items.map((item) => <p><b>{word}</b><cf-copy-button text={item.name} /></p>)}"#.into(),
        // The property computes nothing, but its condition does.
        format!(r#"{note}{{s.title !== "" && <cf-copy-button text={{s.title}} />}}"#),
        // One function computes both values for all rows.
        r#"{s.items.map((item) => <p><b>{shown(s.note)}</b><cf-copy-button text={last(s.names) + item.name} /></p>)}"#.into(),
        // Other ways to make rows.
        r#"{s.names.map((name) => <p><b>{s.note}</b><cf-copy-button text={name} /></p>)}"#.into(),
        r#"{s.names.filter((name) => name !== "").map((name) => <p><b>{s.note}</b><cf-copy-button text={name} /></p>)}"#.into(),
        r#"{s.items.filter((item) => item.name !== "").toSorted((a, b) => (a.name < b.name ? -1 : 1)).slice(0, 5).map((item) => <p><b>{s.note}</b><cf-copy-button text={item.name} /></p>)}"#.into(),
        r#"{[...s.items, ...s.items].map((item) => <p><b>{s.note}</b><cf-copy-button text={item.name} /></p>)}"#.into(),
        // A public condition shows both.
        format!("<main>{{s.names.length > 0 && <div>{note}{BOARD}</div>}}</main>"),
        format!("{note}{{s.names.length > 0 ? <div>{note}{BOARD}{COPY}</div> : <p>no names</p>}}"),
        // Who looks at the page is known to all its elements.
        format!("{note}{{!s.absent.includes(viewer) && <div>{BOARD}{COPY}</div>}}"),
        format!(
            "{note}{{s.items.filter((item) => !s.absent.includes(viewer)).map((item) => <p>{BOARD}{COPY}</p>)}}"
        ),
        // So is who may open it.
        format!(r#"{note}{{myRole() !== undefined && <div>{BOARD}{COPY}</div>}}"#),
        format!("{note}{{members().length > 0 && {COPY}}}"),
        format!("{note}<b>{{shown(s.note)}}</b>{{members().map((one) => <p>{COPY}</p>)}}"),
        // A public value chooses the handler of an element around it.
        format!(r#"{note}<div onClick={{s.title !== "" ? add(s) : write(s)}}>{BOARD}{COPY}</div>"#),
        format!(r#"{note}{{s.title !== "" && <p><cf-card onClick={{s.title !== "" ? add(s) : undefined}}><i>{BOARD}</i></cf-card></p>}}"#),
        // The public value has conditions of its own.
        format!("{note}<cf-copy-button text={{last(s.names)}} />"),
        format!(r#"{note}<cf-copy-button text={{s.items.map((item) => item.name).join(", ")}} />"#),
    ];
    for condition in [note, r#"<b>{s.note === "" ? "none" : s.note}</b>"#] {
        for element in [BOARD, COPY] {
            bodies.push([condition, element].concat());
            bodies.push([element, condition].concat());
        }
    }
    for body in bodies {
        let app = written(&body).await;
        for (viewer, own) in [(0, true), (1, false)] {
            let seen = texts(app.view(viewer), "b").contains(&"secret".into());
            assert_eq!(seen, own, "{body}");
        }
        for (signer, own) in [(1, true), (2, false)] {
            assert!(app.receives(signer, "Ada").await, "{body} {signer}");
            assert_eq!(app.receives(signer, "secret").await, own, "{body} {signer}");
        }
        app.shutdown().await;
    }
}

/// A total over private rows stands beside such an element, in either order and
/// in the rows of a public list. Each person sees their own total.
#[tokio::test]
async fn an_element_for_public_data_stands_beside_a_total_over_private_rows() {
    let sum = "<b>{s.notes.reduce((sum, note) => sum + note.text.length, 0)}</b>";
    let count = "<b>{s.notes.length}</b>";
    let named = "<cf-copy-button text={item.name} />";
    let mut bodies = vec![
        format!("{{s.items.map((item) => <div>{sum}{named}</div>)}}"),
        format!("{{s.names.length > 0 && <div>{sum}{BOARD}</div>}}"),
    ];
    for total in [sum, count] {
        for element in [BOARD, COPY] {
            bodies.push([total, element].concat());
            bodies.push([element, total].concat());
        }
    }
    for body in bodies {
        let app = written(&body).await;
        let own = if body.contains(count) { "1" } else { "7" };
        assert_eq!(texts(app.view(0), "b"), [own], "{body}");
        assert_eq!(texts(app.view(1), "b"), ["0"], "{body}");
        for signer in [1, 2] {
            assert!(app.receives(signer, "Ada").await, "{body} {signer}");
        }
        app.shutdown().await;
    }
}

/// Each row has a private field and the button for its public one.
#[tokio::test]
async fn a_row_shows_its_private_field_beside_an_element_for_public_data() {
    let button = "<cf-copy-button text={item.name} />";
    for button in [button, &format!(r#"{{item.name !== "" && {button}}}"#)] {
        let body = format!(
            r#"{{s.items.map((item) => <div>{{item.hint !== "" && <i>{{item.hint}}</i>}}{button}</div>)}}"#
        );
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let mut app = Harness::everyone_writes(plan, &[1]).await;
        app.fire(0, click("Add")).await;
        assert_eq!(app.view(0).one("i").text, "secret");
        assert!(app.receives(1, "Ada").await, "{body}");
        assert!(app.refusal(2).await.is_some(), "{body}");
        app.shutdown().await;
    }
}

/// The order does not help where the private value decides whether the element
/// is there at all, or in how many rows. The compiler does not know which part of
/// a record is private, so the page leaves the element out. The rest of it stays,
/// and the person with the note cannot be told from others by the element.
#[tokio::test]
async fn an_element_that_a_private_value_brings_is_left_out() {
    let own = r#"box.text !== """#;
    let title = "<Board roster={s.title} onAdd={named(s)} />";
    for (body, rest, others) in [
        (format!("{{{own} && {BOARD}}}"), [0, 0], 0),
        (format!("{{{own} && {BOARD}}}{BOARD}"), [0, 0], 1),
        (format!("{BOARD}{{{own} && {BOARD}}}"), [0, 0], 1),
        (
            format!("{{{own} ? <p>{BOARD}</p> : <i>none</i>}}"),
            [1, 0],
            0,
        ),
        // Nothing is computed there, or nothing is given at all.
        (format!("{{{own} && {title}}}"), [0, 0], 0),
        (format!("{{{own} && <p>{title}</p>}}"), [1, 0], 0),
        (format!("{{{own} && {PLAIN}}}"), [0, 0], 0),
        (
            format!(r#"{{{own} && <div>{{s.title !== "" && <p>{title}</p>}}</div>}}"#),
            [1, 0],
            0,
        ),
        // The condition stands around the list, or in its filter.
        (
            format!(
                "{{{own} && <div>{{s.items.map((item) => <p>{{item.name}}{BOARD}</p>)}}</div>}}"
            ),
            [1, 0],
            0,
        ),
        (
            format!(
                "{{s.items.filter((item) => {own}).map((item) => <p>{{item.name}}{title}</p>)}}"
            ),
            [1, 0],
            0,
        ),
        (
            format!(
                "{{s.items.filter((item) => {own}).map((item) => <p>{{item.name}}{{s.title !== \"\" && {title}}}</p>)}}"
            ),
            [1, 0],
            0,
        ),
        (
            format!("{{s.items.map((item) => <p>{{item.name}}{{{own} && {PLAIN}}}</p>)}}"),
            [1, 1],
            0,
        ),
    ] {
        // The page shows it once there is a name, which the other person adds.
        let body = format!(
            "const box = {{ text: s.note, title: s.title }};@@<b>open</b>{{s.names.length > 0 && <div>{body}</div>}}"
        );
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let mut app = Harness::install(plan, &[2, 1]).await;
        app.fire(1, click("Write")).await;
        let added = app.fire(0, click("Add")).await;
        assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
        for (viewer, paragraphs) in [(1, rest[0]), (0, rest[1])] {
            let view = app.view(viewer);
            assert_eq!(texts(view, "b"), ["open"], "{body} {viewer}");
            assert_eq!(view.all("p").count(), paragraphs, "{body} {viewer}");
            assert_eq!(handed(view), others, "{body} {viewer}");
        }
        app.shutdown().await;
    }
}

/// The same pattern as an earlier compiler built it, where an element without any
/// column, and a list, has no template of its own.
fn with_elements_in_place(mut compiled: CompiledPlan) -> CompiledPlan {
    use commonfabric_core_ir::plan::*;
    fn put_back(node: &mut TemplateNode, plan: &ExecutablePlan, gone: &mut Vec<TemplateNode>) {
        if let TemplateNode::Region { arms, .. } = node {
            let shown = arms.values().map(|id| &plan.templates[id].root);
            let shown: Vec<_> = shown.collect();
            let element = |root: &&&TemplateNode| {
                matches!(
                    root,
                    TemplateNode::Component { .. }
                        | TemplateNode::Guest { .. }
                        | TemplateNode::List { .. }
                )
            };
            if let Some(&root) = shown.iter().find(element) {
                gone.push(std::mem::replace(node, root.clone()));
            }
        } else if let TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } =
            node
        {
            for child in children {
                put_back(child, plan, gone);
            }
        }
    }
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    let before = plan.clone();
    let mut unused = vec![];
    for template in plan.templates.values_mut() {
        let mut gone = vec![];
        put_back(&mut template.root, &before, &mut gone);
        for region in gone {
            let TemplateNode::Region { selector, arms, .. } = region else {
                unreachable!()
            };
            template.holes.remove(&selector);
            unused.extend(arms.into_values());
        }
    }
    plan.templates.retain(|id, _| !unused.contains(id));
    plan.labels.retain(|target, _| {
        !matches!(target, LabelTarget::TemplateExistence { template, .. } if unused.contains(template))
    });
    assert_ne!(plan, before);
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    compiled
}

/// A private value before the element gives it a label where the compiler cannot
/// put the element first. Then only the element is missing, and only while the
/// page needs the private value. A plan from before leaves out what the condition
/// around the element shows.
#[tokio::test]
async fn an_element_goes_and_comes_back_with_the_label_of_its_condition() {
    let note = r#"{s.names.length > 0 && <b>{shown(s.note)}</b>}"#;
    for element in [
        BOARD,
        // The element itself computes something there.
        r#"<Team roster={["To", s.title]} />"#,
        "<p><i>{s.title}</i><Plain /></p>",
        // A list stands below the condition.
        "<div><i>{s.title}</i>{members().slice(0, 1).map((one) => <p><Plain /></p>)}</div>",
    ] {
        let body = format!(
            "{note}<button onClick={{clear(s)}}>Clear</button>{{s.chosen === undefined && {element}}}"
        );
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let mut plans = vec![(plan.clone(), usize::from(element.contains("<i>")))];
        if element.contains(PLAIN) {
            plans.push((with_elements_in_place(plan), 0));
        }
        for (plan, rest) in plans {
            let mut app = Harness::install(plan, &[1, 2]).await;
            app.fire(0, click("Write")).await;
            for (button, own, there) in [
                ("", vec![], 1),
                ("Add", vec!["secret"], 0),
                ("Clear", vec![], 1),
            ] {
                if !button.is_empty() {
                    let result = app.fire(1, click(button)).await;
                    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
                }
                let view = app.view(0);
                assert_eq!(texts(view, "b"), own, "{body} {button}");
                assert_eq!(handed(view), there, "{body} {button}");
                let title = usize::from(element.contains("<i>"));
                let title = if there == 0 { rest } else { title };
                assert_eq!(texts(view, "i").len(), title, "{body} {button}");
            }
            app.shutdown().await;
        }
    }
}

/// A text field that may not show its text is blank, and the page around it stays.
/// Here it edits another field than the one that it shows. A plan from before has
/// the text field and the element in one template.
#[tokio::test]
async fn a_blank_text_field_leaves_the_element_beside_it() {
    let body = format!(
        r#"{{s.title !== "" && <p><b>open</b><cf-textarea value={{s.other ? s.note : s.words}} oncf-input={{type(s)}} />{PLAIN}</p>}}"#
    );
    let mut modules = modules("PerUser", "CurrentPrincipal", &body);
    let source = modules.get_mut("main.tsx").unwrap();
    *source = source
        .replace(
            "  absent: ",
            "  words: PerSession<Default<string, \"\">>;\n  other: PerSession<Default<boolean, true>>;\n  absent: ",
        )
        .replace(
            "const clear = ",
            "const type = handler<{ detail: { value: string } }, State>((event, s) => { s.words = event.detail.value; });\nconst clear = ",
        );
    let plan = compile_modules(modules);
    for plan in [plan.clone(), with_elements_in_place(plan)] {
        let mut app = Harness::install(plan, &[1]).await;
        for step in ["", "Write"] {
            if !step.is_empty() {
                app.fire(0, click(step)).await;
            }
            let view = app.view(0);
            assert_eq!(texts(view, "b"), ["open"], "{step}");
            assert_eq!(view.all("cf-textarea").count(), 1, "{step}");
            assert_eq!(handed(view), 1, "{step}");
            assert!(!app.commands_hold(0, "secret"), "{step}");
        }
        app.shutdown().await;
    }
}

/// The label of a value decides, not the value: a value that fails, or that its
/// place could not take, brings no other answer. A copy button in a public place
/// stays there without the text that it may not have.
#[tokio::test]
async fn an_element_does_not_show_what_the_private_value_is() {
    let copy = |text: &str| format!("<cf-copy-button text={{{text}}} />");
    for (element, there) in [
        (copy("box.text"), 1),
        (copy("strict(box.text)"), 1),
        ("<Team roster={[box.text]} />".into(), 0),
        // The place of the guest is public, and only what it gets is not.
        (
            "{s.title !== \"\" && <Team roster={[box.text]} />}".into(),
            0,
        ),
        (format!("{{strict(box.text) !== \"\" && {PLAIN}}}"), 0),
        (
            r#"<cf-copy-button text="Ada"><i>{box.text}</i></cf-copy-button>"#.into(),
            1,
        ),
        (
            r#"<cf-copy-button text="Ada"><i>{strict(box.text)}</i></cf-copy-button>"#.into(),
            1,
        ),
        (
            r#"<cf-copy-button text="Ada"><a href={box.text}>x</a></cf-copy-button>"#.into(),
            1,
        ),
    ] {
        let body = format!("const box = {{ text: s.note, title: s.title }};@@<b>open</b>{element}");
        for note in ["", "other", "https://example.com/", "javascript:alert(1)"] {
            let mut modules = modules("PerUser", "CurrentPrincipal", &body);
            let source = modules.get_mut("main.tsx").unwrap();
            let default =
                |note: &str| format!(r#"note: PerUser<Private<Default<string, "{note}">>>"#);
            *source = source.replace(&default(""), &default(note));
            let mut app = Harness::install(compile_modules(modules), &[1]).await;
            assert_eq!(texts(app.view(0), "b"), ["open"], "{element} {note}");
            assert_eq!(handed(app.view(0)), there, "{element} {note}");
            if element == copy("box.text") && !note.is_empty() {
                assert!(!app.commands_hold(0, note), "{element} {note}");
            }
            app.shutdown().await;
        }
    }
}

/// An installed plan from before keeps working. What the nearest condition shows
/// goes with the element, also if the element is in a list there. A page without
/// a condition is refused. A button that copies on a press stays.
#[tokio::test]
async fn an_installed_page_leaves_out_what_is_around_the_element() {
    let ends = r#"if (s.note === "other") throw new Error("note");"#;
    let note = "<b>{shown(s.note)}</b>";
    let list =
        |element: &str| format!("<div>{{members().map((one) => <p><i>x</i>{element}</p>)}}</div>");
    for (body, now, before) in [
        (format!("<b>none</b>{PLAIN}"), [0, 1], Some([0, 1])),
        (
            format!("<b>none</b>{{s.chosen === undefined && <p><i>x</i>{PLAIN}</p>}}"),
            [1, 1],
            Some([1, 1]),
        ),
        (
            format!("{note}{{s.chosen === undefined && <p><i>x</i>{PLAIN}</p>}}"),
            [1, 0],
            Some([0, 0]),
        ),
        (
            format!("{note}{{s.chosen === undefined && {}}}", list(PLAIN)),
            [1, 0],
            Some([0, 0]),
        ),
        (
            format!("{note}{{s.chosen === undefined && {}}}", list(ADA)),
            [1, 1],
            Some([1, 1]),
        ),
        (format!("{ends}@@<b>none</b>{PLAIN}"), [0, 0], None),
        (format!("{ends}@@<b>none</b>{ADA}"), [0, 1], Some([0, 1])),
    ] {
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        for (plan, expected) in [
            (with_elements_in_place(plan.clone()), before),
            (plan, Some(now)),
        ] {
            let Some(expected) = expected else {
                let app = Harness::unopened(plan, 1).await;
                assert!(app.refusal(1).await.is_some(), "{body}");
                app.shutdown().await;
                continue;
            };
            let app = Harness::install(plan, &[1]).await;
            let view = app.view(0);
            assert_eq!(texts(view, "b"), ["none"], "{body}");
            assert_eq!([view.all("i").count(), handed(view)], expected, "{body}");
            app.shutdown().await;
        }
    }
}

/// The same page with the guest or the map at its top in the place of each button.
/// The compiler refuses such a page, but a server can get the plan.
fn with_buttons_replaced(mut compiled: CompiledPlan) -> CompiledPlan {
    use commonfabric_core_ir::plan::*;
    fn each(node: &mut TemplateNode, change: &mut impl FnMut(&mut TemplateNode)) {
        change(node);
        if let TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } = node {
            children.iter_mut().for_each(|child| each(child, change));
        }
    }
    let is = |node: &TemplateNode, tag: &str| matches!(node, TemplateNode::Component { component, .. } if *component == tag.into());
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    let mut by = None;
    for template in plan.templates.values_mut() {
        each(&mut template.root, &mut |node| {
            if is(node, "cf-map") || matches!(node, TemplateNode::Guest { .. }) {
                by = Some(node.clone());
            }
        });
    }
    let by = by.unwrap();
    for template in plan.templates.values_mut() {
        each(&mut template.root, &mut |node| {
            if is(node, "cf-copy-button") {
                *node = by.clone();
            }
        });
    }
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    compiled
}

/// A button that copies only on a press tells nobody that it is there. So a
/// private value can decide that, also in a plan from before, and a public value
/// of the page stays public there. The text itself is public.
#[tokio::test]
async fn a_button_that_copies_on_a_press_stands_where_a_private_value_brings_it() {
    let title = "<cf-copy-button text={s.title} />";
    let list = |rows: &str, element: &str| format!("{{{rows}.map((row) => <p>{element}</p>)}}");
    // All rows share what one function computes for them.
    let all = |rows: &str| {
        let rows = list(rows, "<cf-copy-button text={all} />");
        format!("const all = last(s.names);@@{rows}")
    };
    let mine = "s.notes";
    let filtered = r#"s.items.filter((item) => s.note !== "")"#;
    let cut = "s.items.slice(0, s.note.length)";
    for (body, there) in [
        (format!("{{s.note !== \"\" && <p>{ADA}</p>}}"), 1),
        (format!("{{s.note !== \"\" && {title}}}"), 1),
        (list(mine, ADA), 1),
        (list(mine, title), 1),
        (all(mine), 1),
        (list(filtered, ADA), 1),
        (list(filtered, title), 1),
        (all(filtered), 1),
        (list(cut, ADA), 1),
        (list(cut, title), 1),
        (all(cut), 1),
        (
            format!("{{s.note !== \"\" && <div>{}</div>}}", list("s.items", ADA)),
            1,
        ),
    ] {
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let mut plans = vec![plan.clone()];
        if body.contains(ADA) {
            plans.push(with_elements_in_place(plan));
        }
        for plan in plans {
            let mut app = Harness::install(plan, &[1, 2]).await;
            for (button, there) in [("Add", 0), ("Write", there)] {
                let result = app.fire(0, click(button)).await;
                assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
                assert_eq!(handed(app.view(0)), there, "{body} {button}");
                assert_eq!(handed(app.view(1)), 0, "{body} {button}");
            }
            assert!(!app.receives(1, "private").await, "{body}");
            app.shutdown().await;
        }
    }
}

/// A guest and a map in the same rows stay away because of why the row is there,
/// although all that they get is public.
#[tokio::test]
async fn a_guest_or_a_map_does_not_stand_in_a_row_that_a_private_value_brings() {
    for element in [PLAIN, "<cf-map zoom={3} />"] {
        for rows in [
            "s.notes",
            r#"s.items.filter((item) => s.note !== "")"#,
            "s.items.slice(0, s.note.length)",
        ] {
            let body = format!("{element}{{{rows}.map((row) => <p>{ADA}</p>)}}");
            let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
            let count = |view: &View| handed(view) + view.all("cf-map").count();
            // Only the element is missing, and not the one at the top.
            let mut app = Harness::install(with_buttons_replaced(plan.clone()), &[1, 2]).await;
            for button in ["Add", "Write"] {
                let result = app.fire(0, click(button)).await;
                assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
            }
            assert_eq!(app.view(0).all("p").count(), 1, "{body}");
            assert_eq!(count(app.view(0)), 1, "{body}");
            assert_eq!(count(app.view(1)), 1, "{body}");
            app.shutdown().await;
        }
        // An element without a place of its own takes its row with it, and a row
        // is a part of the page. The answer is the same for a list without rows and
        // for one that fails.
        for rows in [
            r#"members().filter((one) => s.note !== "")"#,
            r#"members().filter((one) => one.role !== "owner" || s.note === "other")"#,
            r#"members().filter((one) => one.role !== "owner" || strict(s.note) !== "")"#,
            "members().slice(0, s.note.length)",
        ] {
            let body = format!("{element}{{{rows}.map((row) => <p>{ADA}</p>)}}");
            for note in ["", "secret", "other"] {
                let mut modules = modules("PerUser", "CurrentPrincipal", &body);
                let source = modules.get_mut("main.tsx").unwrap();
                *source = source.replace(
                    r#"Default<string, "">"#,
                    &format!(r#"Default<string, "{note}">"#),
                );
                let plan = with_elements_in_place(compile_modules(modules));
                let app = Harness::unopened(plan.clone(), 1).await;
                assert!(app.refusal(1).await.is_none(), "{body} {note}");
                app.shutdown().await;
                let app = Harness::unopened(with_buttons_replaced(plan), 1).await;
                assert!(app.refusal(1).await.is_some(), "{body} {note}");
                app.shutdown().await;
            }
        }
    }
}

/// A list inside a row does not make the reason for that row public. The guest or
/// the map in its rows is there only where everyone may know why the outer row is.
#[tokio::test]
async fn an_element_in_a_list_inside_a_row_needs_a_public_reason_for_that_row() {
    let list = |element: &str| format!("s.names.map((n) => <li><i>{{n}}</i>{element}</li>)");
    let plain = list(PLAIN);
    for inside in [
        plain.clone(),
        list("<Team roster={[n]} />"),
        list("<cf-map zoom={3} />"),
        // The list has a condition around it, or another list.
        format!(r#"s.title !== "" && {plain}"#),
        format!(r#"s.title !== "" && <div>{{{plain}}}</div>"#),
        format!("members().slice(0, 1).map((one) => <div>{{{plain}}}</div>)"),
        // The page computes the condition, and the row only passes it on.
        format!("open && <div>{{{plain}}}</div>"),
        format!("<div><i>Ada</i>{{open && {PLAIN}}}</div>"),
    ] {
        for (test, there) in [
            (r#"box.text !== """#, false),
            (r#"s.title !== "none""#, true),
        ] {
            let body = format!(
                "const box = {{ text: s.note, title: s.title }}; const open = s.names.some((name) => name !== \"\");@@<b>open</b>{{s.items.filter((item) => {test}).map((item) => <p>{{item.name}}<cf-copy-button text={{s.title}} />{{{inside}}}</p>)}}"
            );
            let count = |view: &View| handed(view) + view.all("cf-map").count();
            let app = written(&body).await;
            let (writer, other) = (app.view(0), app.view(1));
            assert_eq!(writer.all("p").count(), 1, "{body}");
            assert_eq!(other.all("p").count(), usize::from(there), "{body}");
            for view in [writer, other] {
                assert_eq!(texts(view, "b"), ["open"], "{body}");
                // A button in the row keeps the public text of the page.
                let rows = view.all("p").count();
                assert_eq!(count(view), rows + usize::from(there), "{body}");
            }
            // Only the element is missing in the list.
            assert_eq!(texts(writer, "i"), ["Ada"], "{body}");
            app.shutdown().await;
        }
    }

    // A plan from before has the same answer. What a condition inside the row shows
    // goes with the element, and without a condition the page is refused.
    let list = "members().slice(0, 1).map((one) => <i><Plain /></i>)";
    let around = format!(r#"s.title !== "" && <div>{{{list}}}</div>"#);
    for (test, there) in [
        (r#"box.text !== """#, false),
        (r#"s.title !== "none""#, true),
    ] {
        for (inside, opens) in [(list, there), (&around, true)] {
            let body = format!(
                "const box = {{ text: s.note, title: s.title }};@@{{members().slice(0, 1).filter((one) => {test}).map((one) => <p>{{{inside}}}</p>)}}"
            );
            let mut modules = modules("PerUser", "CurrentPrincipal", &body);
            let source = modules.get_mut("main.tsx").unwrap();
            *source = source.replace(r#"Default<string, "">"#, r#"Default<string, "secret">"#);
            let plan = with_elements_in_place(compile_modules(modules));
            if !opens {
                let app = Harness::unopened(plan, 1).await;
                assert!(app.refusal(1).await.is_some(), "{body}");
                app.shutdown().await;
                continue;
            }
            let app = Harness::install(plan, &[1]).await;
            let rows = [app.view(0).all("p").count(), handed(app.view(0))];
            assert_eq!(rows, [1, usize::from(there)], "{body}");
            app.shutdown().await;
        }
    }
}

/// A value that belongs to the tab can bring a row, too, and gives the same answer.
#[tokio::test]
async fn a_tab_leaves_out_an_element_in_a_row_that_its_own_private_value_brings() {
    for (test, there) in [
        (r#"box.text !== """#, false),
        (r#"s.title !== "none""#, true),
    ] {
        for element in [PLAIN, "<cf-map zoom={3} />"] {
            let body = format!(
                "const box = {{ text: s.note, title: s.title }};@@{{s.items.filter((item) => {test}).map((item) => <p>{{item.name}}{element}</p>)}}"
            );
            let plan = compile_modules(modules("PerSession", "CurrentPrincipal", &body));
            let mut app = Harness::install(plan, &[1]).await;
            for button in ["Add", "Write"] {
                app.fire(0, click(button)).await;
            }
            let view = app.view(0);
            assert_eq!(view.all("p").count(), 1, "{body}");
            let count = handed(view) + view.all("cf-map").count();
            assert_eq!(count, usize::from(there), "{body}");
            app.shutdown().await;
        }
    }
}

/// The browser computes what a list of the tab brings, because the server does not
/// have the list. The label of the list still decides about the element.
#[tokio::test]
async fn a_tab_leaves_out_an_element_that_its_own_private_list_brings() {
    let answer = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;
    let many = "box.many > 0 && <p>ELEMENT</p>";
    // The compiler refuses these rows for a private list. They read nothing that
    // the space stores, because the server computes such rows without the list.
    let rows = "s.notes.map((note) => <p><Plain /></p>)";
    let lists = ["Private<Default<Note[], []>>", "Default<Note[], []>"];
    for (condition, list, there) in [
        (many, lists[0], false),
        (many, lists[1], true),
        (rows, lists[1], true),
        (r#"s.title !== "" && <p>ELEMENT</p>"#, lists[0], true),
    ] {
        for (element, served) in [(PLAIN, ""), (PLAIN, answer), (BOARD, ""), (BOARD, answer)] {
            let body = format!(
                "const box = {{ many: s.notes.length, title: s.title }};@@<b>{{s.notes.length}}</b>{{{condition}}}{served}"
            )
            .replace("ELEMENT", element);
            let mut modules = modules("PerSession", "CurrentPrincipal", &body);
            let source = modules.get_mut("main.tsx").unwrap();
            *source = source
                .replace("  type PerSession,", "  generateText, type PerSession,")
                .replace(lists[0], list);
            let mut app = Harness::install(compile_modules(modules), &[1]).await;
            for button in ["Add", "Write"] {
                app.fire(0, click(button)).await;
            }
            let view = app.view(0);
            assert_eq!(texts(view, "b"), ["1"], "{body}");
            assert_eq!(view.all("p").count(), 1, "{body}");
            assert_eq!(handed(view), usize::from(there), "{list} {body}");
            app.shutdown().await;
        }
    }
}

/// Whether an element is there is the same for each private value, also for one
/// that fails, or that ends the function of a step.
#[tokio::test]
async fn an_element_is_there_or_missing_for_every_private_value() {
    let ends = r#"if (box.text === "other") throw new Error("note");"#;
    let shows = |rows: &str, row: &str| format!("{{{rows}.map((item) => <p>{row}</p>)}}");
    for (body, there) in [
        // A step before the last one gives each row such a value.
        (shows("s.items.map((item) => strict(box.text))", PLAIN), 0),
        (
            shows(
                &format!("s.items.map((item) => {{ {ends} return item.name; }})"),
                PLAIN,
            ),
            0,
        ),
        // The row itself has it.
        (shows("s.items", "<b>{strict(box.text)}</b><Plain />"), 1),
        (
            shows(
                "s.items",
                r#"{s.names.some((n) => strict(box.text) === n) ? "x" : "y"}<Plain />"#,
            ),
            1,
        ),
        (
            shows("s.items", r#"{strict(box.text) === "word" && <Plain />}"#),
            0,
        ),
        (
            format!("{{s.items.map((item) => {{ {ends} return <p>x<Plain /></p>; }})}}"),
            0,
        ),
        // A filter needs it for its answer.
        (
            shows(
                r#"s.items.filter((item) => strict(box.text) === "word")"#,
                PLAIN,
            ),
            0,
        ),
        (
            shows(
                &format!(r#"s.items.filter((item) => {{ {ends} return item.name !== ""; }})"#),
                PLAIN,
            ),
            0,
        ),
    ] {
        for element in [PLAIN, "<cf-map zoom={3} />"] {
            let body = format!(
                "const box = {{ text: s.note, title: s.title }};@@<b>open</b>{}",
                body.replace(PLAIN, element)
            );
            for note in ["fine", "other"] {
                let mut modules = modules("PerUser", "CurrentPrincipal", &body);
                let source = modules.get_mut("main.tsx").unwrap();
                *source = source.replace(
                    r#"Private<Default<string, "">>"#,
                    &format!(r#"Private<Default<string, "{note}">>"#),
                );
                let mut app = Harness::install(compile_modules(modules), &[1]).await;
                app.fire(0, click("Add")).await;
                let view = app.view(0);
                assert!(view.all("b").count() > 0, "{note} {body}");
                let count = handed(view) + view.all("cf-map").count();
                assert_eq!(count, there, "{note} {body}");
                app.shutdown().await;
            }
        }
    }
}

/// A filter answers for one row without the private text and for another one with it.
/// The row that is there in every case has the element or not in every case, too,
/// also if the filter fails and the list is gone. The rows of a plain `map` stand each
/// for themselves.
#[tokio::test]
async fn a_row_does_not_show_what_a_filter_said_about_another_one() {
    let some = r#"boxes.some((box) => box.text === "other")"#;
    let ends = r#"boxes.some((box) => strict(box.text) !== "word")"#;
    let filter = |test: &str| format!(r#"s.items.filter((item) => item.name !== "" || {test})"#);
    let order = ".toSorted((a, b) => (a.name < b.name ? -1 : 1))";
    let forms = [
        (filter(some), 0),
        (filter(ends), 0),
        (filter(some) + ".map((item) => item.name)", 0),
        (filter(ends) + r#".filter((item) => item.name !== "z")"#, 0),
        (filter(some) + order, 0),
        (filter(some) + ".slice(0, 1)", 0),
        (filter(ends) + order + ".slice(0, 5)", 0),
        (filter("s.title === \"\""), 1),
        (
            r#"s.items.map((item) => item.name !== "" ? "y" : boxes.map((box) => strict(box.text)).join())"#.into(),
            1,
        ),
    ];
    let public = r#"s.items.push({ name: "Ada", hint: "secret" });"#;
    for (at, (rows, there)) in forms.iter().enumerate() {
        let body = format!(
            r#"const boxes = s.notes.map((note) => ({{ text: note.text, one: 1 }}));@@<b>open</b>{{{rows}.map((item) => <p>x<Plain /><cf-map zoom={{3}} /></p>)}}"#
        );
        // The first two forms also with a note that belongs to the tab.
        for scope in &["PerUser", "PerSession"][..if at < 2 { 2 } else { 1 }] {
            for note in ["fine", "other"] {
                let mut modules = modules(scope, "CurrentPrincipal", &body);
                let source = modules.get_mut("main.tsx").unwrap();
                let hidden = format!(r#"{public} s.items.push({{ name: "", hint: "secret" }});"#);
                *source = source
                    .replace(public, &hidden)
                    .replace(r#"text: "private""#, &format!(r#"text: "{note}""#));
                let mut app = Harness::install(compile_modules(modules), &[1]).await;
                for button in ["Add", "Write"] {
                    let result = app.fire(0, click(button)).await;
                    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
                    let view = app.view(0);
                    assert_eq!(texts(view, "b"), ["open"], "{note} {button} {body}");
                    let seen = [handed(view), view.all("cf-map").count()];
                    assert_eq!(seen, [*there; 2], "{scope} {note} {button} {body}");
                }
                app.shutdown().await;
            }
        }
    }
}

/// The server finds the rows of these filters by an index, but not if a private field
/// lets another row in. It sends the reason for each row with the row. The tab leaves
/// out the guest or the map by that reason, whatever the private field is, and shows
/// it if the filter does not read that field.
#[tokio::test]
async fn a_row_that_an_index_finds_does_not_show_what_the_filter_said_about_another_one() {
    for (test, own) in [
        ("item.rank === 2 || item.done", 0),
        ("item.rank === 2", 1),
        // One index answers both tests. The private one counts, whatever it says.
        ("item.rank === 2 && item.open", 1),
        ("item.rank === 2 && !item.done", 0),
        ("!item.done && item.rank === 2", 0),
        (r#"item.rank === 2 && item.open && s.note === """#, 0),
    ] {
        for (element, done) in [(PLAIN, false), (PLAIN, true), ("<cf-map zoom={3} />", true)] {
            let body = format!(
                "{element}{{s.items.filter((item) => {test}).map((item) => <p>{ADA}</p>)}}"
            );
            let mut modules = modules("PerUser", "CurrentPrincipal", &body);
            let source = modules.get_mut("main.tsx").unwrap();
            let hidden = "interface Item { name: string; hint: ";
            let (start, rest) = source.split_once(hidden).unwrap();
            let (hint, rest) = rest.split_once(" }\n").unwrap();
            let flag = hint.replace("<string,", "<boolean,");
            *source = format!("{start}{hidden}{hint}; rank: number; open: boolean; done: {flag} }}\n{rest}")
                .replace(
                    r#"s.items.push({ name: "Ada", hint: "secret" });"#,
                    &format!(
                        r#"s.items.push({{ name: "Bob", hint: "secret", rank: 1, open: {done}, done: {done} }}); s.items.push({{ name: "Ada", hint: "secret", rank: 2, open: true, done: false }});"#
                    ),
                );
            let plan = with_buttons_replaced(compile_modules(modules));
            // Only the first person may read the private field.
            let viewers: &[u8] = if test.contains("done") { &[1] } else { &[1, 2] };
            let mut app = Harness::install(plan, viewers).await;
            for (button, wrote) in [("Add", false), ("Write", true)] {
                let result = app.fire(0, click(button)).await;
                assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
                for person in 0..viewers.len() {
                    let view = app.view(person);
                    // The filter reads the note of the person who has the page.
                    let rows = match test {
                        _ if wrote && person == 0 && test.contains("s.note") => 0,
                        _ if done && test.contains("||") => 2,
                        _ => 1,
                    };
                    assert_eq!(view.all("p").count(), rows, "{person} {button} {body}");
                    let there = handed(view) + view.all("cf-map").count();
                    assert_eq!(there, 1 + own, "{person} {button} {done} {body}");
                }
            }
            app.shutdown().await;
        }
    }
}

/// A request for a list alone chooses its rows by their number. Then each of them is
/// there because of the whole list. The page takes all rows, each for its own reason.
#[tokio::test]
async fn a_request_that_counts_rows_needs_that_everyone_may_know_the_list() {
    for (text, public) in [("s.note", false), ("s.title", true)] {
        let body = format!("{{members().map((one) => <p>{{{text}}}<Plain /></p>)}}");
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let plan = with_elements_in_place(plan);
        let decoded = commonfabric_core_ir::plan::decode_executable(&plan.plan_bytes).unwrap();
        let app = Harness::unopened(plan, 1).await;
        assert!(app.refusal(1).await.is_none(), "{body}");
        let lists = decoded.templates.values().filter_map(|t| match &t.root {
            commonfabric_core_ir::plan::TemplateNode::List { view, .. } => Some(view.0),
            commonfabric_core_ir::plan::TemplateNode::Element { children, .. } => {
                children.iter().find_map(|node| match node {
                    commonfabric_core_ir::plan::TemplateNode::List { view, .. } => Some(view.0),
                    _ => None,
                })
            }
            _ => None,
        });
        let lists: Vec<_> = lists.collect();
        assert_eq!(lists.len(), 1);
        assert_eq!(
            app.refusal_of(1, lists[0]).await.is_none(),
            public,
            "{body}"
        );
        app.shutdown().await;
    }
}

/// A style refuses the page for a text that it does not take, also without such an
/// element. The page then does not open without the element instead, which would
/// be an answer to the text and not to its label.
#[tokio::test]
async fn an_element_is_not_left_out_for_the_text_of_a_value() {
    let styled = r#"<i style={box.text}>x</i>"#;
    for element in [
        styled.to_string(),
        format!(r#"<cf-copy-button text="Ada">{styled}</cf-copy-button>"#),
    ] {
        for (note, opens) in [("color: red", true), ("other", false)] {
            let body = format!("const box = {{ text: s.note, title: s.title }};@@{element}");
            let mut modules = modules("PerUser", "CurrentPrincipal", &body);
            let source = modules.get_mut("main.tsx").unwrap();
            let note = format!(r#"PerUser<Private<Default<string, "{note}">>>"#);
            *source = source.replace(r#"PerUser<Private<Default<string, "">>>"#, &note);
            let app = Harness::unopened(compile_modules(modules), 1).await;
            assert_eq!(app.refusal(1).await.is_none(), opens, "{body} {note}");
            app.shutdown().await;
        }
    }
}

/// The server and the browser give the same answer in each place: beside a
/// private value, in a row, in a drawn pattern, and where a value could end the
/// page. The other order draws the element where the condition is public.
#[tokio::test]
async fn a_page_with_a_missing_element_shows_the_rest() {
    let chosen = format!("{{s.chosen === undefined && {BOARD}}}");
    let wish = format!("{{s.wished === undefined && {BOARD}}}");
    let note = "<b>{shown(s.note)}</b>";
    for (body, there) in [
        (format!("{note}{chosen}"), 0),
        (format!("{chosen}{note}"), 1),
        (format!("{note}{wish}"), 0),
        (format!("{wish}{note}"), 1),
        (
            format!("{{members().map((one) => <p>{note}{chosen}</p>)}}"),
            0,
        ),
        (
            format!("{{members().map((one) => <p>{chosen}{note}</p>)}}"),
            1,
        ),
        ("<Card title={s.title} note={s.note} />".into(), 0),
        // The statement ends the page for another note.
        (
            format!(
                r#"if (s.note === "other") throw new Error("note");@@<b>{{s.note}}</b>{PLAIN}"#
            ),
            0,
        ),
        (
            format!("const word = shown(s.note);@@<b>{{word}}</b>{PLAIN}"),
            1,
        ),
    ] {
        let mut modules = modules("PerUser", "CurrentPrincipal", &body);
        let source = modules.get_mut("main.tsx").unwrap();
        *source = source.replace(
            r#"note: PerUser<Private<Default<string, "">>>"#,
            r#"note: PerUser<Private<Default<string, "secret">>>"#,
        );
        let app = Harness::install(compile_modules(modules), &[1]).await;
        assert_eq!(texts(app.view(0), "b"), ["secret"], "{body}");
        assert_eq!(handed(app.view(0)), there, "{body}");
        let card = usize::from(body.contains("Card"));
        assert_eq!(texts(app.view(0), "i").len(), card, "{body}");
        app.shutdown().await;
    }
}

/// Changes the pattern that the page draws.
fn with_drawn(
    mut compiled: CompiledPlan,
    change: impl FnOnce(CompiledPlan) -> CompiledPlan,
) -> CompiledPlan {
    use commonfabric_core_ir::plan::*;
    let mut drawn = compiled.clone();
    let [link] = &mut compiled.links[..] else {
        panic!("one drawn pattern")
    };
    drawn.plan_bytes = std::mem::take(&mut link.plan_bytes);
    drawn.plan_hash = link.plan_hash;
    let old = PlanHash(link.plan_hash);
    let drawn = change(drawn);
    (link.plan_bytes, link.plan_hash) = (drawn.plan_bytes, drawn.plan_hash);
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    for sub in plan.sub_plans.values_mut() {
        assert_eq!(sub.target, SubPlanTarget::Plan { hash: old });
        let hash = PlanHash(link.plan_hash);
        sub.target = SubPlanTarget::Plan { hash };
    }
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    compiled
}

/// The page shows a text in the place of a drawn pattern that is refused. That is
/// a pattern from before, which has a guest in its rows without a condition. The
/// text is public, so it is there for every private value: one that lets no row in,
/// one that lets rows in, and one that fails. Without a private value the pattern
/// is drawn.
#[tokio::test]
async fn a_text_in_the_place_of_a_drawn_pattern_does_not_show_a_private_value() {
    for (test, drawn) in [
        (r#"strict(box.text) !== "" && box.text !== """#, false),
        (r#"strict(k.title) !== """#, true),
    ] {
        let card = format!(
            r#"const Card = pattern((k: PatternState<{{ title: string; note: PerUser<Private<string>> }}>) => {{
  const box = {{ text: k.note, title: k.title }};
  return {{ [UI]: <section>{{members().filter((one) => {test}).map((one) => <p><Plain /></p>)}}<i>card</i></section> }};
}});"#
        );
        for note in ["", "secret", "other"] {
            let body = "<b>open</b><div><Card title={s.title} note={s.note} /></div>";
            let mut modules = modules("PerUser", "CurrentPrincipal", body);
            let source = modules.get_mut("main.tsx").unwrap();
            *source = source.replace(CARD, &card).replace(
                r#"Private<Default<string, "">>"#,
                &format!(r#"Private<Default<string, "{note}">>"#),
            );
            let plan = with_drawn(compile_modules(modules), with_elements_in_place);
            let app = Harness::install(plan, &[1]).await;
            let view = app.view(0);
            assert_eq!(texts(view, "b"), ["open"], "{test} {note}");
            let text = match drawn {
                true => "card",
                false => "This page does not exist, or you cannot open it.",
            };
            assert_eq!(texts(view, "div"), [text], "{test} {note}");
            assert_eq!(handed(view), usize::from(drawn), "{test} {note}");
            app.shutdown().await;
        }
    }
}

/// An element that only draws for the person who has the page tells nobody else
/// that it is there. A public condition brings any element.
#[tokio::test]
async fn an_element_that_hands_out_nothing_can_depend_on_a_private_value() {
    let act = r#"<cf-space-act act="leave" verb="record" />"#;
    for body in [
        r#"{s.note !== "" && <cf-chip label={s.title} />}"#.to_string(),
        r#"{s.note !== "" && <cf-button>{s.title}</cf-button>}"#.into(),
        format!(r#"{{s.note !== "" && {act}}}"#),
        "{s.notes.map((note) => <cf-chip label={note.text} />)}".into(),
        format!(
            r#"{{s.title !== "" && {BOARD}}}{{s.items.map((item) => <p>{{s.note}}{COPY}</p>)}}"#
        ),
    ] {
        let app = written(&body).await;
        for person in [1, 2] {
            assert!(app.refusal(person).await.is_none(), "{body} {person}");
        }
        app.shutdown().await;
    }
}

/// A person who may not read the note gets the same answer whether or not
/// somebody wrote one, in either order.
#[tokio::test]
async fn a_condition_on_a_private_value_tells_another_person_nothing() {
    let condition = r#"{s.note !== "" && <b>{s.note}</b>}"#;
    let total = "<b>secret</b><i>{s.notes.length}</i>";
    for body in [
        [condition, COPY],
        [COPY, condition],
        [total, COPY],
        [COPY, total],
    ] {
        let plan = compile_modules(modules("PerSpace", &owner(), &body.concat()));
        let mut app = Harness::everyone_writes(plan, &[1]).await;
        let mut answers = Vec::new();
        for button in ["Add", "Write"] {
            let result = app.fire(0, click(button)).await;
            assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
            answers.push(app.refusal(2).await);
        }
        assert_eq!(app.view(0).one("b").text, "secret");
        assert_eq!(answers[0], answers[1], "{body:?}");
        app.shutdown().await;
    }
}

/// An element for public data does not learn from a statement that did not fail
/// whether there is a note: the page of its writer lacks it with and without one.
#[tokio::test]
async fn an_element_for_public_data_does_not_show_what_a_private_value_did_not_do() {
    let names = r#"const names = ["Ada"];"#;
    let team = "<Team roster={names} />";
    // The set is there only without a note.
    let absent = r#"const seen = s.note === "" ? new Set<string>() : undefined;"#;
    let add = r#"if (seen !== undefined) seen.add("x");"#;
    let check = r#"if (s.note !== "") throw new Error("note");"#;
    for (body, there) in [
        (format!("{names} {check}@@{team}"), false),
        // The element gets nothing that a page computes.
        (format!("{check}@@{PLAIN}"), false),
        (
            format!("const word = shown(s.note);@@<i>{{word}}</i>{PLAIN}"),
            true,
        ),
        (format!("{names} {absent} {add}@@{team}"), true),
        (format!("{names}@@{team}<i>{{s.note}}</i>"), true),
        // The check needs a set that public data has changed before it.
        (
            format!(
                r#"{names} const word = shown(s.note); const seen = new Set<string>(); seen.add(s.title); if (seen.size > 3) throw new Error("many");@@<i>{{word}}</i>{team}"#
            ),
            true,
        ),
        // Filling the map counts as a change of the list, which the check reads.
        (
            format!(
                r#"{names} const word = shown(s.note); const l = ["x"]; const map = new Map<string, string[]>([["k", l]]); if (l.length > 3) throw new Error("many"); map.set("j", l);@@<i>{{word}}</i>{team}"#
            ),
            true,
        ),
        // The check does not need the note, and something shows its set after a
        // later change.
        (
            format!(
                r#"{names} const word = shown(s.note); const seen = new Set<string>(); if (seen.size > 3) throw new Error("many"); seen.add(word);@@<i>{{word}}{{seen.size}}</i>{team}"#
            ),
            true,
        ),
    ] {
        for note in ["", "secret"] {
            let mut modules = modules("PerSpace", &owner(), &body);
            let source = modules.get_mut("main.tsx").unwrap();
            *source = source.replace(
                r#"note: PerSpace<Private<Default<string, "">>>"#,
                &format!("note: PerSpace<Private<Default<string, {note:?}>>>"),
            );
            let plan = compile_modules(modules);
            // The check ends the page for its writer.
            if !there && !note.is_empty() {
                let app = Harness::unopened(plan, 1).await;
                assert!(app.refusal(1).await.is_some(), "{note} {body}");
                app.shutdown().await;
                continue;
            }
            let app = Harness::install(plan, &[1]).await;
            assert_eq!(handed(app.view(0)), usize::from(there), "{note} {body}");
            app.shutdown().await;
        }
    }
}

/// The errors of a page with this body.
fn rejected(body: &str) -> Vec<commonfabric_core_compiler::Diagnostic> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    match compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: modules("PerUser", "CurrentPrincipal", body),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }) {
        CompileResponse::Rejected(diagnostics) => diagnostics,
        _ => panic!("{body} compiles"),
    }
}

/// An element for public data still does not take a private value, or one that a
/// private value decided.
#[test]
fn an_element_for_public_data_takes_nothing_that_a_private_value_decided() {
    for value in [
        "s.note",
        r#"s.note === "" ? "none" : s.names.join(", ")"#,
        "String(s.notes.length)",
    ] {
        for element in [
            format!("<Board roster={{{value}}} onAdd={{named(s)}} />"),
            format!("<cf-copy-button text={{{value}}} />"),
        ] {
            let diagnostics = rejected(&element);
            let named = |rule: &str| diagnostics.iter().any(|found| found.rule == rule);
            assert!(named("D18"), "{element}: {diagnostics:?}");
        }
    }
    // The row computes this from its own private field.
    let element = "{s.notes.map((note) => <p><cf-copy-button text={s.title + note.text} /></p>)}";
    assert!(rejected(element).iter().any(|found| found.rule == "D18"));
}

/// Where the compiler knows that a private value decides whether such an element
/// is there, it says so and names a way on.
#[test]
fn the_compiler_refuses_an_element_that_a_private_value_brings() {
    for (name, element) in [
        ("a guest", BOARD),
        ("a guest", "<Board roster={s.title} onAdd={named(s)} />"),
        ("a guest", PLAIN),
        ("cf-map", "<cf-map center={{ lat: 1, lng: 2 }} />"),
    ] {
        for (before, after) in [
            (r#"{s.note !== "" && "#, "}"),
            ("{s.notes.length > 0 && ", "}"),
            (r#"{s.note === "" ? <i>none</i> : "#, "}"),
            (r#"{s.note === "" ? "#, " : <i>none</i>}"),
            (r#"{s.note !== "" && <div>{s.title !== "" && "#, "}</div>}"),
            ("{s.notes.map((note) => <p>{note.text}", "</p>)}"),
            // Another handler makes what is in the element anew.
            (
                r#"<div onClick={s.note !== "" ? add(s) : write(s)}><p>"#,
                "</p></div>",
            ),
            (
                r#"<div onClick={s.title !== "" ? add(s) : write(s)}><div onClick={s.note !== "" ? add(s) : undefined}>"#,
                "</div></div>",
            ),
            (
                r#"{s.note !== "" && <div>{s.items.map((item) => <p>{item.name}"#,
                "</p>)}</div>}",
            ),
            (
                r#"{s.items.filter((item) => s.note !== "").map((item) => <p>{item.name}"#,
                "</p>)}",
            ),
            (
                r#"{s.items.filter((item) => s.note !== "").map((item) => <p>{item.name}{s.items.map((one) => <i>"#,
                "</i>)}</p>)}",
            ),
            // The number of public rows in a window over both lists tells how many
            // private ones are in it.
            (
                r#"{[...s.items, ...s.items.filter((item) => s.note !== "")].slice(-2).map((item) => <p>{item.name}"#,
                "</p>)}",
            ),
            (
                r#"{[...s.items, ...s.items.filter((item) => s.note !== "")].slice(-2).filter((item) => item.name !== "").map((item) => <p>{item.name}"#,
                "</p>)}",
            ),
        ] {
            let body = [before, element, after].concat();
            let diagnostics = rejected(&body);
            let found = diagnostics.iter().any(|found| {
                found.rule == "D18"
                    && found.message.starts_with(&format!("{name} hands out"))
                    && found.message.contains("Put it outside")
            });
            assert!(found, "{body}: {diagnostics:?}");
            // A button that copies on a press can be there.
            compile_modules(modules(
                "PerUser",
                "CurrentPrincipal",
                &[before, ADA, after].concat(),
            ));
        }
    }
}
