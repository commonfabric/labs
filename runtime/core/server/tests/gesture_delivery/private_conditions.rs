//! Elements that take public data only, beside a condition on a private value.
use super::*;

const PAGE: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, guest, handler, pattern, type PatternState,
  type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: READER }]>;
interface State {
  note: SCOPE<Private<Default<string, "">>>;
  names: PerSpace<Default<string[], []>>;
  title: PerSpace<Default<string, "Ada">>;
  items: PerSpace<Default<Item[], []>>;
  notes: PerUser<Private<Default<Note[], []>>>;
}
interface Item { name: string; hint: Confidential<string, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }]> }
interface Note { text: string }
const shown = (text: string): string => { for (const one of [text]) if (one !== "") return one; return "none"; };
const last = (names: readonly string[]): string => { let out = ""; for (const name of names) if (name !== "") out = name; return out; };
interface Contract { inputs: { roster: string }; verbs: { add: { name: string } } }
const Board = guest<Contract>({ document: "./index.html", script: "./guest.js" });
const Team = guest<{ inputs: { roster: string[] }; verbs: {} }>({ document: "./index.html", script: "./guest.js" });
const write = handler<void, State>((_, s) => { s.note = "secret"; s.notes.push({ text: "private" }); });
const add = handler<void, State>((_, s) => { s.names = [...s.names, "Ada"]; s.items.push({ name: "Ada", hint: "secret" }); });
const named = handler<{ name: string }, State>(({ name }, s) => { s.names = [...s.names, name]; });
export default pattern((s: PatternState<State>) => { STATEMENTS return {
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
        .replace("STATEMENTS", statements)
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

const BOARD: &str = r#"<Board roster={s.names.join(", ")} onAdd={named(s)} />"#;
const COPY: &str = r#"<cf-copy-button text={s.names.join(", ")} />"#;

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
        r#"{s.items.map((item) => <p><b>{shown(s.note)}</b><cf-copy-button text={last(s.names)} /></p>)}"#.into(),
        // A public condition shows both.
        format!("<main>{{s.names.length > 0 && <div>{note}{BOARD}</div>}}</main>"),
        format!("{note}{{s.names.length > 0 ? <div>{note}{BOARD}{COPY}</div> : <p>no names</p>}}"),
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
        for (signer, own) in [(1, true), (2, false)] {
            assert!(app.receives(signer, "Ada").await, "{body} {signer}");
            assert_eq!(app.receives(signer, "secret").await, own, "{body} {signer}");
        }
        app.shutdown().await;
    }
}

/// The order does not help where the private value decides whether the element
/// is there at all, or in how many rows. The page opens, and the browser gives such
/// an element no value (VIEW-83). One beside it that is always there gets its own.
#[tokio::test]
async fn an_element_that_a_private_value_brings_gets_no_value() {
    for (body, beside) in [
        (format!(r#"{{s.note !== "" && {BOARD}}}"#), false),
        (format!(r#"{{s.note !== "" && {BOARD}}}{BOARD}"#), true),
        (format!(r#"{BOARD}{{s.note !== "" && {BOARD}}}"#), true),
        (
            format!(r#"{{s.note === "" ? <i>none</i> : <div>{BOARD}</div>}}"#),
            false,
        ),
        (
            format!("{{s.notes.map((note) => <div><i>{{note.text}}</i>{COPY}</div>)}}"),
            false,
        ),
    ] {
        // The page shows it once there is a name, which the other person adds.
        let body = format!("{{s.names.length > 0 && <div>{body}</div>}}");
        let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
        let mut app = Harness::install(plan, &[2, 1]).await;
        app.fire(1, click("Write")).await;
        app.fire(0, click("Add")).await;
        app.reload(1).await;
        assert_eq!(app.commands_hold(1, "Ada"), beside, "{body}");
        let view = app.view(1);
        let elements = view.all("cf-iframe").chain(view.all("cf-copy-button"));
        assert_eq!(elements.count(), 1 + usize::from(beside), "{body}");
        app.shutdown().await;
    }
}

/// A person who may not read the note gets the same page whether or not somebody
/// wrote one, in either order.
#[tokio::test]
async fn a_condition_on_a_private_value_tells_another_person_nothing() {
    let condition = r#"{s.note !== "" && <b>{s.note}</b>}"#;
    let element = r#"<cf-copy-button text={s.names.join(", ")} />"#;
    for body in [[condition, element], [element, condition]] {
        let plan = compile_modules(modules("PerSpace", &owner(), &body.concat()));
        let mut app = Harness::everyone_writes(plan, &[1]).await;
        let mut answers = Vec::new();
        for button in ["Add", "Write"] {
            let result = app.fire(0, click(button)).await;
            assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
            let mut first = app.first(2).await;
            first.positions = Default::default();
            first.dictionaries.identifiers.fill(0);
            answers.push(first);
        }
        assert_eq!(app.view(0).one("b").text, "secret");
        assert_eq!(answers[0], answers[1], "{body:?}");
        app.shutdown().await;
    }
}

/// A statement that can fail only because of a private value makes the values of the
/// page private. An element for public data gets none of them, although nothing
/// failed. With a note, the statement fails and there is no page.
#[tokio::test]
async fn an_element_for_public_data_does_not_show_what_a_private_value_did_not_do() {
    let names = r#"const names = ["Ada"];"#;
    let team = "<Team roster={names} />";
    // The set is there only without a note.
    let absent = r#"const seen = s.note === "" ? new Set<string>() : undefined;"#;
    let add = r#"if (seen !== undefined) seen.add("x");"#;
    let check = r#"if (s.note !== "") throw new Error("note");"#;
    for (body, public) in [
        (format!("{names} {check}@@{team}"), false),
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
            if !public && !note.is_empty() {
                let app = Harness::unopened(plan, 1).await;
                assert!(app.refusal(1).await.is_some(), "{note} {body}");
                app.shutdown().await;
                continue;
            }
            let mut app = Harness::install(plan, &[1]).await;
            app.reload(0).await;
            assert_eq!(app.commands_hold(0, "Ada"), public, "{note} {body}");
            app.shutdown().await;
        }
    }
}

/// An element for public data still does not take a private value, or one that a
/// private value decided.
#[test]
fn an_element_for_public_data_takes_nothing_that_a_private_value_decided() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    for value in ["s.note", r#"s.note === "" ? "none" : s.names.join(", ")"#] {
        for element in [
            format!("<Board roster={{{value}}} onAdd={{named(s)}} />"),
            format!("<cf-copy-button text={{{value}}} />"),
        ] {
            let CompileResponse::Rejected(diagnostics) = compile_in_process(&CompileRequest {
                entry: "main.tsx".into(),
                modules: modules("PerUser", "CurrentPrincipal", &element),
                lock: None,
                edits: Default::default(),
                lock_mode: LockMode::Init,
                limits: Default::default(),
            }) else {
                panic!("{element} compiles")
            };
            let named = |rule: &str| diagnostics.iter().any(|found| found.rule == rule);
            assert!(named("D18"), "{element}: {diagnostics:?}");
        }
    }
}
