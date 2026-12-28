//! Checks that a property for public data is computed before the conditions on
//! private data that stand before it, and when it keeps its place.

use super::*;

/// A page that shows a private note before `body`.
fn page(before: &str, body: &str) -> String {
    r#"
import {type Confidential, type CurrentPrincipal, type Default, type MaxConfidentiality, pattern, type PatternState, type PerSpace, type PerUser, UI, type Wish} from '@commonfabric/pattern-language';
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Names = Default<string[], []>;
interface Item { name: string; rank: number }
interface State {
  note: PerUser<Confidential<Default<string, "">, Own>>;
  size: PerUser<Confidential<Default<number, 0>, Own>>;
  names: PerSpace<Names>;
  others: PerSpace<Names>;
  limited: PerSpace<MaxConfidentiality<Names, Own>>;
  item?: PerSpace<Item>;
  items: PerSpace<Default<Item[], []>>;
  wished?: Wish<string, "home", "title">;
}
const firstRow = (items: readonly Item[]): string => { for (const item of items) if (item.rank > 1) return item.name; return "none"; };
const strict = (text: string): string => { if (text === "z") throw new Error("z"); return text; };
const last = (names: readonly string[]): string => { let out = ""; for (const name of names) if (name !== "") out = name; return out; };
export const Page = pattern((s: PatternState<State>) => { BEFORE return { [UI]: <main>{s.note !== "" && <i>{s.note}</i>}BODY</main> }; });
"#
    .replace("BEFORE", before)
    .replace("BODY", body)
}

/// Compiles a page and draws it from another pattern. Gives the plans of both.
fn plans(before: &str, body: &str) -> [ExecutablePlan; 2] {
    let page = page(before, body);
    let around = r#"
import {type Default, pattern, type PatternState, type PerSpace, UI} from '@commonfabric/pattern-language';
import {Page} from './page.tsx';
interface State { names: PerSpace<Default<string[], []>> }
export const Around = pattern((s: PatternState<State>) => ({ [UI]: <main><Page names={s.names} /></main> }));
"#;
    let alone = accepted(&request(&page)).1;
    let mut nested = request(around);
    nested.modules.insert("page.tsx".into(), page);
    let response = compile_in_process(&nested);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let [page] = compiled.links.as_slice() else {
        panic!("{} plans", compiled.links.len())
    };
    [alone, decode_hashed_executable(&page.plan_bytes).unwrap().0]
}

/// Whether the page computes its last value, which is the text of the button,
/// before its first one, which is the condition on the note.
fn first(plan: &ExecutablePlan) -> bool {
    let pages = plan.functions.iter().filter_map(|function| {
        let page = &function.body;
        let mut makers: Vec<_> = page.parameters.iter().map(|_| 0).collect();
        for (at, ins) in page.instructions.iter().enumerate() {
            makers.extend(ins.result.map(|_| at));
        }
        let fields = page.instructions.iter().rev().find_map(|ins| {
            if let Operation::RecordNew { fields } = &ins.operation {
                return Some(fields);
            }
            None
        })?;
        let at = |field: usize| makers[fields[field].value.0 as usize];
        (fields.len() > 2).then(|| at(fields.len() - 1) < at(0))
    });
    let pages: Vec<_> = pages.collect();
    assert_eq!(pages.len(), 1);
    pages[0]
}

#[test]
fn a_property_for_public_data_is_computed_first() {
    for (value, expected) in [
        // The pattern around it binds `names`, and could bind it to private
        // data. It leaves `others` to the page.
        (r#"s.names.join(", ")"#, [true, false]),
        (r#"s.others.join(", ")"#, [true, true]),
        ("last(s.others)", [true, true]),
        ("firstRow(s.items)", [true, true]),
        // Someone can write private data in it.
        (r#"s.limited.join(", ")"#, [false, false]),
        // What the wish or the reference leads to can be private.
        (r#"s.wished ?? """#, [false, false]),
        (r#"s.item?.name ?? """#, [false, false]),
    ] {
        let body = format!("<cf-copy-button text={{{value}}} />");
        let found = plans("", &body).map(|plan| first(&plan));
        assert_eq!(found, expected, "{value}");
    }
}

/// Nothing in the body of a pattern assigns a variable again.
#[test]
fn a_property_that_reads_a_variable_is_computed_first() {
    let before = r#"let all = s.others.join(", ");"#;
    for value in [r#"[all].join("")"#, "last(s.others)"] {
        let body = format!(
            "{{s.others.length > 0 && <div><b>{{all}}</b><i>{{s.note}}</i><cf-copy-button text={{{value}}} /></div>}}"
        );
        assert_eq!(
            plans(before, &body).map(|plan| first(&plan)),
            [true; 2],
            "{value}"
        );
    }
}

/// A rule or a handler that reads the rows fails where the function does, also
/// if no value of the row needs it.
#[test]
fn a_function_that_can_fail_stays_beside_the_property() {
    let calls = ["cf-copy-button text", "p title"].map(|property| {
        let body = format!(
            r#"{{s.others.length > 0 && ["x"].map((n) => {{ strict(s.note); return <{property}={{n + s.others.join("")}} />; }})}}"#
        );
        plans("", &body).map(|plan| {
            let calls = |body: &Block| format!("{body:?}").matches("Call {").count();
            let calls: usize = plan.functions.iter().map(|f| calls(&f.body)).sum();
            assert!(calls > 0);
            calls
        })
    });
    assert_eq!(calls[0], calls[1]);
}

/// The author learns which element can be missing for the person who wrote the
/// note, and what helps. Nothing is said where the element is always there.
#[test]
fn the_author_learns_that_an_element_can_be_missing() {
    const NOTE: &str = r#"{s.note !== "" && <i>{s.note}</i>}"#;
    let board = "<Board />";
    let wish = format!("{{s.wished === undefined && {board}}}");
    let chosen = format!("{{s.item === undefined && {board}}}");
    let in_row = format!("{{s.items.map((row) => <p>{{row.name}}{chosen}</p>)}}");
    let public = format!("{{s.others.length > 0 && {board}}}");
    let text = r#"<cf-copy-button text={s.wished ?? ""} />"#;
    let drawing = "{s.item === undefined && <cf-text>x</cf-text>}";
    let notices = |source: &str| {
        let guest = r#"const Board = guest<{ inputs: {}; verbs: {} }>({ document: "./index.html", script: "./guest.js" });"#;
        let source = source
            .replace(
                "import {type Confidential",
                "import {guest, type Confidential",
            )
            .replace("pattern-language';", &format!("pattern-language'; {guest}"));
        let mut request = request(&source);
        for (file, text) in [
            ("guest.js", "// Guest SDK"),
            ("index.html", "<main></main>"),
        ] {
            request.modules.insert(file.into(), text.into());
        }
        let compiled = accepted(&request).0;
        let diagnostics = compiled.diagnostics.into_iter();
        diagnostics
            .filter(|d| d.rule == "CLIENT-62")
            .collect::<Vec<_>>()
    };
    for (body, missing) in [
        (&*wish, Some("a guest")),
        (&chosen, Some("a guest")),
        // The button stays, but without its text.
        (text, Some("cf-copy-button text")),
        (board, None),
        (&public, None),
        // The note is not in the rows.
        (&in_row, None),
        // These hand out nothing by being there.
        (drawing, None),
        (
            r#"{s.item === undefined && <cf-copy-button text="Ada" />}"#,
            None,
        ),
    ] {
        let after = page("", body);
        let found = notices(&after);
        assert_eq!(found.len(), missing.iter().len(), "{body} {found:?}");
        for (notice, name) in found.iter().zip(missing) {
            assert_eq!(notice.severity, Severity::Notice);
            let line = after.lines().nth(notice.line - 1).unwrap();
            let place = &line[notice.column - 1..];
            assert!(
                place.starts_with(if body == text { "text" } else { "Board" }),
                "{notice:?}"
            );
            let message = format!("{name} can be missing for a person who has a value in note at");
            assert!(notice.message.starts_with(&message), "{notice:?}");
        }
        // The move that the notice names helps.
        let before = after
            .replace(NOTE, "")
            .replace("</main>", &format!("{NOTE}</main>"));
        assert_ne!(before, after);
        assert_eq!(notices(&before), [], "{body}");
        // There is no private value before it, or nothing chooses by one.
        for other in ["", "<button disabled={s.size > 1}>Send</button>"] {
            assert_eq!(notices(&after.replace(NOTE, other)), [], "{body} {other}");
        }
    }
}
