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
}
interface Contract { inputs: { roster: string }; verbs: { add: { name: string } } }
const Board = guest<Contract>({ document: "./index.html", script: "./guest.js" });
const write = handler<void, State>((_, s) => { s.note = "secret"; });
const add = handler<void, State>((_, s) => { s.names = [...s.names, "Ada"]; });
const named = handler<{ name: string }, State>(({ name }, s) => { s.names = [...s.names, name]; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={write(s)}>Write</button>
    <button onClick={add(s)}>Add</button>
    BODY
  </main>,
}));"#;

fn modules(scope: &str, reader: &str, body: &str) -> std::collections::BTreeMap<String, String> {
    let source = PAGE
        .replace("READER", reader)
        .replace("SCOPE", scope)
        .replace("BODY", body);
    [
        ("main.tsx".into(), source),
        ("guest.js".into(), "// Guest SDK".into()),
        ("index.html".into(), "<main></main>".into()),
    ]
    .into()
}

/// The page opens in either order, and the element shows the public value. Each
/// person has a note of their own, and the other person does not get it.
#[tokio::test]
async fn an_element_for_public_data_stands_beside_a_condition_on_a_private_value() {
    let conditions = [
        r#"{s.note !== "" && <b>{s.note}</b>}"#,
        r#"<b>{s.note === "" ? "none" : s.note}</b>"#,
    ];
    let elements = [
        r#"<Board roster={s.names.join(", ")} onAdd={named(s)} />"#,
        r#"<cf-copy-button text={s.names.join(", ")} />"#,
    ];
    for condition in conditions {
        for element in elements {
            for body in [[condition, element], [element, condition]] {
                let body = body.concat();
                let plan = compile_modules(modules("PerUser", "CurrentPrincipal", &body));
                let mut app = Harness::install(plan, &[1, 2]).await;
                for button in ["Write", "Add"] {
                    let result = app.fire(0, click(button)).await;
                    assert!(
                        matches!(result.outcome, Some(Outcome::Committed { .. })),
                        "{body}: {:?}",
                        result.outcome
                    );
                }
                assert_eq!(app.view(0).one("b").text, "secret", "{body}");
                assert!(
                    !texts(app.view(1), "b").contains(&"secret".into()),
                    "{body}"
                );
                for (signer, own) in [(1, true), (2, false)] {
                    assert!(app.receives(signer, "Ada").await, "{body} {signer}");
                    assert_eq!(app.receives(signer, "secret").await, own, "{body} {signer}");
                }
                app.shutdown().await;
            }
        }
    }
}

/// A person who may not read the note gets the same answer whether or not
/// somebody wrote one, in either order.
#[tokio::test]
async fn a_condition_on_a_private_value_tells_another_person_nothing() {
    let condition = r#"{s.note !== "" && <b>{s.note}</b>}"#;
    let element = r#"<cf-copy-button text={s.names.join(", ")} />"#;
    let owner = format!("{:?}", socket::key(1).did().to_string());
    for body in [[condition, element], [element, condition]] {
        let plan = compile_modules(modules("PerSpace", &owner, &body.concat()));
        let mut app = Harness::install(plan, &[1]).await;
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
