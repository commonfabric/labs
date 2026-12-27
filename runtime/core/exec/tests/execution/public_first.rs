//! Checks that a property for public data is computed before a condition on
//! private data, and that nobody loses a value by that.
use super::row_labels::{Tasks, private};
use super::*;

/// A view of one task, whose text is private by its declaration. `item` is the
/// body of the function that draws the task.
fn view_of(item: &str, text: &str) -> Tasks {
    try_view_of(item, text).unwrap_or_else(|refused| panic!("{item}: {refused}"))
}

/// The same, unless the compiler refuses it.
fn try_view_of(item: &str, text: &str) -> Result<Tasks, String> {
    try_view_with("", item, text)
}

/// The same, with more functions in the module.
pub(super) fn try_view_with(functions: &str, item: &str, text: &str) -> Result<Tasks, String> {
    let mut tasks = try_tasks_with(functions, item, text)?;
    tasks.hide(4);
    Ok(tasks)
}

/// The same with a second task in the view. Which tasks there are is public
/// here, so that a value over all of them can be.
pub(super) fn try_tasks_with(functions: &str, item: &str, text: &str) -> Result<Tasks, String> {
    let source = format!(
        r#"
import {{ type Confidential, type CurrentPrincipal, guest, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }}]>;
const kind = (text: string): string => {{ for (const one of [...text]) if (one === "a") return "a"; return "b"; }};
const add = (names: string[]): string => {{ names.push("a"); return String(names.length); }};
const check = (text: string): void => {{ if (text === "a") throw new Error("a"); }};
const size = (rank: number): string => {{ if (rank > 2) return "large"; return "small"; }};
const strict = (text: string): string => {{ if (text === "z") throw new Error("z"); return "s" + text; }};
const uniq = (names: string[]): string => {{ const all = new Set<string>(names); all.add("x"); if (all.size < 3) throw new Error("few"); return String(all.size); }};
const top = (names: readonly string[]): string => names.filter((name) => name !== "").sort().join(", ");
const last = (names: readonly string[]): string => names.map((name) => name + ".").sort((a, b) => a.length - b.length).reverse().join("");
const ranks = (names: readonly string[]): string => {{ const all = new Map<string, string>(names.map((name): [string, string] => [name, "x"])); all.set("b", "y"); return String(all.size); }};
interface Contract {{ inputs: {{ roster: string[] }}; verbs: {{}} }}
const Board = guest<Contract>({{ document: "./index.html", script: "./guest.js" }});
interface Task {{ text: Private<string>; rank: number; parent?: Task }}
interface State {{ tasks: Task[] }}
{functions}export const Work = pattern((s: PatternState<State>) => ({{ [UI]: <main>{{s.tasks.map((t) => {{ {item} }})}}</main> }}));
"#
    );
    let mut tasks = Tasks::with_plan(*try_compile_pattern(&source)?);
    tasks.insert(3, private(), text, Some(4));
    tasks.insert(4, private(), "parent", None);
    Ok(tasks)
}

/// The columns that bring an element with a template of its own, where no
/// condition of the source does. They are always `true`.
fn own_columns(plan: &ExecutablePlan) -> BTreeSet<u32> {
    let constants = plan.functions.iter().flat_map(|function| {
        let instructions = &function.body.instructions;
        // The results have the numbers after the parameters.
        let results = instructions.iter().filter(|i| i.result.is_some());
        let results: Vec<_> = results.map(|i| &i.operation).collect();
        let constant = |ValueId(value): ValueId| {
            let result = (value as usize).checked_sub(function.body.parameters.len());
            result.is_some_and(|at| matches!(results.get(at), Some(Operation::Constant { .. })))
        };
        let Some(Operation::RecordNew { fields }) = instructions.last().map(|i| &i.operation)
        else {
            return vec![];
        };
        let fields = fields.iter().filter(|field| constant(field.value));
        fields.map(|field| field.field).collect()
    });
    let constants: BTreeSet<_> = constants.collect();
    let selectors = plan.templates.values().flat_map(|template| {
        fn regions(node: &TemplateNode, out: &mut Vec<HoleId>) {
            match node {
                TemplateNode::Region { selector, .. } => out.push(*selector),
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => {
                    children.iter().for_each(|child| regions(child, out));
                }
                _ => {}
            }
        }
        let mut found = vec![];
        regions(&template.root, &mut found);
        found.into_iter().map(|hole| template.holes[&hole].field.0)
    });
    selectors
        .filter(|field| constants.contains(field))
        .collect()
}

/// Each other column of the task, and whether everyone may read it.
pub(super) fn columns(tasks: &mut Tasks) -> Vec<(String, bool)> {
    let public = tasks.labels.public();
    let row = tasks.view().unwrap().rows.remove(0).record;
    fn text(datum: &Datum) -> String {
        match &*datum.value {
            Value::Text(text) => String::from_utf16(&text.to_utf16()).unwrap(),
            Value::Array(items) => items.iter().map(|item| text(item) + ";").collect(),
            value => format!("{value:?}"),
        }
    }
    let shown = |datum: &Datum| (text(datum), datum.label == public);
    match &*row.value {
        Value::Record(fields) => {
            let own = own_columns(&tasks.plan);
            let others = fields.iter().filter(|(field, _)| !own.contains(field));
            others.map(|(_, datum)| shown(datum)).collect()
        }
        _ => vec![shown(&row)],
    }
}

/// Which columns of the task another person may read, for a private text.
fn seen_by_others(item: &str, text: &str) -> Vec<bool> {
    let columns = columns(&mut view_of(item, text));
    columns.into_iter().map(|(_, public)| public).collect()
}

#[test]
fn a_property_for_public_data_does_not_depend_on_a_private_condition_before_it() {
    let copy = "<cf-copy-button text={String(t.rank)} />";
    for (item, seen) in [
        (
            format!("return <div><i>{{kind(t.text)}}</i>{copy}</div>;"),
            vec![false, true],
        ),
        (
            format!("return <div>{copy}<i>{{kind(t.text)}}</i></div>;"),
            vec![true, false],
        ),
        (
            format!(r#"return <div>{{t.text === "a" && <i>x</i>}}{copy}</div>;"#),
            vec![false, true],
        ),
        // The condition is in a statement before the view.
        (
            format!("const word = kind(t.text); return <div><i>{{word}}</i>{copy}</div>;"),
            vec![false, true],
        ),
        // The public value has a condition of its own.
        (
            "return <div><i>{kind(t.text)}</i><cf-copy-button text={size(t.rank)} /></div>;".into(),
            vec![false, true],
        ),
        // A public condition shows both, before and after another private value.
        (
            format!(
                "return <div>{{t.rank > 0 && <div><i>{{kind(t.text)}}</i>{copy}</div>}}</div>;"
            ),
            vec![true, false, true],
        ),
        (
            format!(
                "return <div><i>{{kind(t.text)}}</i>{{t.rank > 0 && <div><i>{{kind(t.text)}}</i>{copy}</div>}}</div>;"
            ),
            vec![false, true, false, true],
        ),
        // What is not such a property keeps its place.
        (
            "return <div><i>{kind(t.text)}</i><b>{String(t.rank)}</b></div>;".into(),
            vec![false, false],
        ),
    ] {
        for text in ["a", "z"] {
            assert_eq!(seen_by_others(&item, text), seen, "{item} {text}");
        }
    }
}

/// A statement that ends the function for one of the texts shows which one it
/// is, if somebody gets a value only without it.
#[test]
fn a_property_keeps_its_place_after_a_statement_that_can_fail() {
    let copy = "<cf-copy-button text={String(t.rank)} />";
    for statement in [
        r#"if (t.text === "a") throw new Error("a");"#,
        "check(t.text);",
    ] {
        let item = format!("{statement} return <div><b>{{size(t.rank)}}</b>{copy}</div>;");
        for text in ["a", "z"] {
            assert_eq!(seen_by_others(&item, text), [false, false], "{item}");
        }
    }
}

/// What a row shows does not decide that it is there. A statement does that can
/// end the function, also one that all rows share and one that did not end it.
#[test]
fn a_row_says_what_decided_that_it_is_there() {
    let all = r#"s.tasks.map((u) => u.text).join("")"#;
    for (statement, public) in [
        (String::new(), true),
        ("const word = kind(t.text);".into(), true),
        (format!("const word = kind({all});"), true),
        ("check(String(t.rank));".into(), true),
        ("check(t.text);".into(), false),
        (format!("check({all});"), false),
        (r#"if (t.text === "a") throw new Error("a");"#.into(), false),
        // It fails for a public reason after it has read the private text.
        (
            r#"const word = kind(t.text); if (t.rank > 0) throw new Error("b");"#.into(),
            true,
        ),
        (
            format!(r#"const word = kind({all}); if (t.rank > 0) throw new Error("b");"#),
            true,
        ),
    ] {
        let item = format!("{statement} return <div><i>{{t.text}}</i></div>;");
        // The label is the same if the private text ends the row.
        for text in ["a", "z"] {
            let mut tasks = view_of(&item, text);
            let row = tasks.view().unwrap().rows.remove(0);
            let everyone = *row.existence() == tasks.labels.public();
            assert_eq!(everyone, public, "{item} {text}");
            let failed = row.record.reason().is_some();
            if statement.contains("t.rank >") {
                assert!(failed, "{item} {text}");
            } else {
                assert_ne!(row.record.label, tasks.labels.public(), "{item} {text}");
            }
        }
    }
}

/// Moved to the front, the property would make the rank before it private.
#[test]
fn a_property_that_might_be_private_keeps_its_place() {
    for (property, seen) in [
        // The compiler knows no more than that one part of the record is private.
        (
            r#"{({ word: kind(t.text), rank: t.rank }).word === "a" && <cf-copy-button text={String(t.rank)} />}"#,
            vec![true, false, false],
        ),
        // The parent row is private, which is known only at run time.
        (
            "<cf-copy-button text={String(t.parent?.rank ?? 7)} />",
            vec![true, false],
        ),
    ] {
        let item = format!("return <div><i>{{String(t.rank)}}</i>{property}</div>;");
        for text in ["a", "z"] {
            assert_eq!(seen_by_others(&item, text), seen, "{item} {text}");
        }
    }
}

/// The order costs nothing. Both sources have the same expressions.
#[test]
fn a_property_costs_the_same_wherever_it_stands() {
    let copy = "<cf-copy-button text={size(t.rank)} />";
    let word = "<i>{kind(t.text)}</i>";
    let cost = |item: &str| {
        let (output, fuel) = view_of(item, "some text").measured_view();
        output.unwrap();
        fuel
    };
    let [after, before] = [[word, copy], [copy, word]]
        .map(|parts| cost(&format!("return <div>{}</div>;", parts.concat())));
    assert_eq!(after, before);

    let statements = ["const word = kind(t.text);", "check(String(t.rank));"];
    let [after, before] = [[0, 1], [1, 0]].map(|order| {
        let statements = order.map(|at| statements[at]).concat();
        cost(&format!(
            "{statements} return <div><i>{{word}}</i>{copy}</div>;"
        ))
    });
    assert_eq!(after, before);

    // What a statement can do is found out once for all rows, so one more row
    // costs the same with much other code in it.
    let functions = "const many = (n: number, all: string[]): string => { if (n === 1) return all[0] ?? size(n); if (n === 2) return all[1] ?? size(n); if (n === 3) return all[2] ?? size(n); return \"\"; };";
    let fuel = |item: &str, last: u16| {
        let mut tasks = try_view_with(functions, item, "some text").unwrap();
        for row in 5..=last {
            tasks.insert(row, private(), "some text", None);
        }
        let (output, fuel) = tasks.measured_view();
        assert_eq!(output.unwrap().rows.len(), usize::from(last) - 2);
        fuel
    };
    let [short, long] = ["size(t.rank)", r#"many(t.rank, ["a"])"#].map(|rest| {
        let [with, without] = ["check(t.text);", ""].map(|statement| {
            let item = format!("{statement} return <i>{{{rest}}}</i>;");
            fuel(&item, 40) - fuel(&item, 20)
        });
        with - without
    });
    assert_eq!(short, long);

    // Nothing under the condition is private, so it is not split.
    let [with, without] = ["cf-copy-button text", "p title"].map(|property| {
        cost(&format!(
            "return <div>{word}{{t.rank > 0 && <div><b>{{size(t.rank)}}</b><{property}={{size(t.rank)}} /></div>}}</div>;"
        ))
    });
    assert_eq!(with, without);
}

/// A function changes a list. What reads the list before that and after it
/// keeps its place, and the function runs once.
#[test]
fn a_property_keeps_its_place_beside_a_function_that_changes_a_list() {
    let read = r#"<b>{names.join("")}</b>"#;
    let word = "<i>{kind(t.text)}</i>";
    for (parts, expected) in [
        (
            [read, word, "<cf-copy-button text={add(names)} />"].concat(),
            vec!["", "a", "1"],
        ),
        (
            format!(
                "{read}{{t.rank > 0 && <div><b>{{add(names)}}</b>{word}<cf-copy-button text={{String(t.rank)}} /></div>}}{read}"
            ),
            vec!["", "Bool(true)", "1", "a", "3", "a"],
        ),
    ] {
        let item = format!("const names: string[] = []; return <div>{parts}</div>;");
        let found = columns(&mut view_of(&item, "a"));
        let values: Vec<_> = found.iter().map(|(value, _)| value).collect();
        assert_eq!(values, expected, "{item}");
    }
}

/// A function fills a list, or fails and could have changed it. Whoever reads
/// the list gets the value that the order of the source gives.
#[test]
fn a_list_shows_no_other_value_because_a_property_moves() {
    let word = "<i>{kind(t.text)}</i>";
    let under = |list: &str, elements: &str| {
        format!(
            r#"return <div>{{t.rank > 0 && ["x"].map((n) => {{ const l = {list}; return <div>{elements}{word}</div>; }})}}</div>;"#
        )
    };
    for (item, expected) in [
        (
            under("[n]", "<b>{add(l)}</b><Board roster={l} />"),
            vec!["Bool(true)", "2", "x;a;", "a"],
        ),
        (
            under("[n]", "<Board roster={l} /><b>{add(l)}</b>"),
            vec!["Bool(true)", "x;a;", "2", "a"],
        ),
        (
            under(
                "s.tasks.map((x) => String(x.rank) + n)",
                "<b>{add(l)}</b><Board roster={l} />",
            ),
            vec!["Bool(true)", "3", "3x;4x;a;", "a"],
        ),
        // The change would move out of the condition, and what shows the list not.
        (
            under(
                "[n]; const more = add(l)",
                r#"<cf-copy-button text={more} /><b>{l.join("")}</b>"#,
            ),
            vec!["Bool(true)", "2", "xa", "a"],
        ),
        (
            under(
                "[n]",
                r#"<b>{l.join("")}</b><cf-copy-button text={add(l) + "x"} />"#,
            ),
            vec!["Bool(true)", "x", "2x", "a"],
        ),
        (
            format!(
                r#"const l = [String(t.rank)]; return <div><b>{{l.join("")}}</b>{word}<cf-copy-button text={{uniq(l)}} /></div>;"#
            ),
            vec!["3", "a", FAILED],
        ),
        // The condition reads the list through a variable too.
        (
            format!(r#"const names: string[] = [String(t.rank)]; let l = names; return <div>{{t.rank > 0 && <p><b>{{add(l)}}</b>{word}<cf-copy-button text={{names.join("")}} /></p>}}</div>;"#),
            vec!["Bool(true)", "2", "a", "3a"],
        ),
        (
            format!(r#"const names: string[] = [String(t.rank)]; let l = names; return <div>{{t.rank > 0 && <p>{word}<b>{{l.join("")}}</b><cf-copy-button text={{add(names)}} /></p>}}</div>;"#),
            vec!["Bool(true)", "a", "3", "2"],
        ),
        (
            format!(r#"const names: string[] = [String(t.rank)]; let l = names; return <div>{{t.rank > 0 && <p>{{t.rank > 1 && <b>{{add(l)}}</b>}}{word}<cf-copy-button text={{names.join("")}} /></p>}}</div>;"#),
            vec!["Bool(true)", "Bool(true)", "2", "a", "3a"],
        ),
        // Two elements use one change of a list from before the condition.
        (
            r#"const names: string[] = [String(t.rank)]; return <div>{t.rank > 0 && ["x"].map((n) => { const size = add(names); return <div><cf-copy-button text={size} /><i>{size + kind(t.text)}</i></div>; })}<b>{names.join("")}</b></div>;"#.into(),
            vec!["Bool(true)", "2", "2a", "3a"],
        ),
        // Both parts of a condition would need another one, in which a function
        // fails.
        (
            r#"const names: string[] = [String(t.rank)]; return <div>{names.length > 0 && <div>{t.rank > 0 && <div><b>{names.join("")}</b><cf-copy-button text={String(t.rank)} /><b>{uniq(names)}</b></div>}<i>{t.text}</i></div>}</div>;"#.into(),
            vec!["Bool(true)", "Bool(true)", "3", "3", FAILED, "a"],
        ),
        // The arm shows nothing that it computes.
        (
            r#"const names: string[] = [String(t.rank)]; return <div>{t.rank > 0 && ["x"].map((n) => { add(names); return <hr />; })}{t.rank > 5 && ["x"].map((n) => { add(names); return <hr />; })}<b>{names.join("")}</b></div>;"#.into(),
            vec!["Bool(true)", "Bool(false)", "3a"],
        ),
        (
            r#"const names: string[] = [String(t.rank)]; return <div>{t.rank > 5 ? <i>x</i> : ["x"].map((n) => { const size = add(names); return <hr />; })}<b>{names.join("")}</b></div>;"#.into(),
            vec!["Bool(false)", "3a"],
        ),
        // The statement changes the list and can end the row.
        (
            r#"const names = [String(t.rank)]; const before = names.join(""); const word = kind(t.text); if (t.rank > 0) { add(names); if (names.length > 5) throw new Error("a"); } return <div><cf-copy-button text={before} /><i>{word}</i></div>;"#.into(),
            vec!["3", "a"],
        ),
        // The statement needs a variable that a private value decides.
        (
            r#"const before = String(t.rank); let word = kind(t.text); if (word === "9") throw new Error("a"); return <div><cf-copy-button text={before} /><i>{word}</i></div>;"#.into(),
            vec!["3", "a"],
        ),
        // A list has two names, and the check reads it after a change.
        (
            r#"const l = ["x"]; let m = l; const word = kind(t.text); add(m); if (l.length > 2) throw new Error("m"); return <div><i>{word}</i><i>{m.join("")}</i></div>;"#.into(),
            vec!["a", "xa"],
        ),
        // Private code changes what the statement reads, and moves with it.
        (
            format!(r#"const names = [String(t.rank)]; const more = add(names); const seen = new Set<string>(); seen.add(kind(t.text)); if (seen.size > 5 && more === "9") throw new Error("a"); return <div><cf-copy-button text={{names.join("")}} />{word}</div>;"#),
            vec!["3a", "a"],
        ),
        // Nothing shows the second use, which can fail.
        (
            r#"const names: string[] = [String(t.rank)]; return <div>{t.rank > 0 && ["x"].map((n) => { const size = add(names); strict(size); return <div><cf-copy-button text={size} />WORD</div>; })}<b>{names.join("")}</b></div>;"#.replace("WORD", word),
            vec!["Bool(true)", "2", "a", "3a"],
        ),
    ] {
        let found = columns(&mut view_of(&item, "a"));
        let values: Vec<_> = found.iter().map(|(value, _)| value).collect();
        assert_eq!(values, expected, "{item}");
    }
}

/// The ordinary ways to compute a public value from a list. Each moves, also
/// where it can fail.
#[test]
fn a_property_moves_with_the_lists_that_only_it_uses() {
    let word = "<i>{kind(t.text)}</i>";
    let names = r#"const names = ["c", String(t.rank)].map((n) => n + "y");"#;
    for property in [
        r#"cf-copy-button text={names.map((n) => n + "x").join("")}"#,
        r#"cf-copy-button text={names.filter((n) => n !== "").toSorted().join("")}"#,
        "cf-copy-button text={String(new Set(names).size)}",
        // A copy is changed.
        r#"cf-copy-button text={String(new Set(names).add("b").size)}"#,
        "cf-copy-button text={top(names)}",
        "cf-copy-button text={last(names)}",
        "cf-copy-button text={ranks(names)}",
        "cf-copy-button text={strict(names[0] ?? \"\")}",
        r#"cf-copy-button text={[...names, "x"].join("")}"#,
        "Board roster={names}",
        "Board roster={names.filter((n) => strict(n) !== n)}",
    ] {
        for elements in [
            format!("{word}<{property} />"),
            // Others read the same list.
            format!(
                "<b>{{String(names.length)}}</b>{word}{{t.rank > 0 && <p>{word}<{property} /></p>}}"
            ),
        ] {
            let item = format!("{names} return <div>{elements}</div>;");
            let seen = seen_by_others(&item, "a");
            assert_eq!(seen.last(), Some(&true), "{item}");
        }
    }
    // A statement that can end the row runs first with a change that the
    // property needs too.
    let item = r#"const word = kind(t.text); const names = [String(t.rank)]; const more = add(names); if (more === "9") throw new Error("a"); return <div><i>{word}</i><cf-copy-button text={names.join("")} /></div>;"#;
    assert_eq!(seen_by_others(item, "a"), [false, true]);
    // The check reads a variable, which nothing assigns again.
    let item = r#"const word = kind(t.text); let rank = t.rank; if (rank > 9) throw new Error("many"); return <div><i>{word}</i><cf-copy-button text={size(rank)} /></div>;"#;
    assert_eq!(seen_by_others(item, "a"), [false, true]);
    // Something changes the collection before the check reads it.
    let item = r#"const word = kind(t.text); const seen = new Set<string>(); seen.add("a"); if (seen.size > 3) throw new Error("many"); return <div><i>{word}</i><cf-copy-button text={size(t.rank)} /></div>;"#;
    assert_eq!(seen_by_others(item, "a"), [false, true]);
    // Something shows the collection after a later change of it.
    let item = r#"const word = kind(t.text); const seen = new Set<string>(); if (seen.size > 3) throw new Error("many"); seen.add(word); return <div><i>{word}</i><i>{String(seen.size)}</i><cf-copy-button text={size(t.rank)} /></div>;"#;
    assert_eq!(seen_by_others(item, "a"), [false, false, true]);
    // Two properties share a list that is complete before both.
    let item = format!(
        r#"const shown = ["c", String(t.rank)].filter((n) => n !== "9"); return <div>{word}<cf-copy-button text={{shown.join("")}} /><p>{{String(shown.length)}}</p><Board roster={{shown}} /></div>;"#
    );
    assert_eq!(seen_by_others(&item, "a"), [false, true, false, true]);
}

/// One function computes what all rows show from outside the list. A row that a
/// statement can end keeps the order there too.
#[test]
fn a_value_for_all_rows_is_computed_before_a_private_one() {
    let outside = r#"const word = kind(s.tasks.map((x) => x.text).join("")); const total = size([1, 2, 3].length);"#;
    for (statement, seen) in [("", [false, true]), ("check(t.text);", [false, false])] {
        let item = format!(
            "{outside} {statement} return <div><i>{{word}}</i><cf-copy-button text={{total}} /></div>;"
        );
        assert_eq!(seen_by_others(&item, "z"), seen, "{item}");
    }
}

/// Every method that changes a value, from the compiler's own list. In a view
/// and in a function that the view calls, what reads the value keeps its place.
/// A method that is new in the list needs an example here.
#[test]
fn a_property_keeps_its_place_beside_each_method_that_changes_a_value() {
    let examples = [
        ("Array.push", r#"names.push("x")"#),
        ("Array.pop", "names.pop()"),
        ("Array.shift", "names.shift()"),
        ("Array.unshift", r#"names.unshift("x")"#),
        ("Array.splice", "names.splice(0, 1)"),
        ("Array.sort", "names.sort()"),
        ("Array.reverse", "names.reverse()"),
        ("Array.fill", r#"names.fill("x")"#),
        ("Map.set", r#"counts.set("b", "x")"#),
        ("Map.delete", r#"counts.delete("a")"#),
        ("Set.add", r#"seen.add("x")"#),
        ("Set.delete", r#"seen.delete("a")"#),
        // It changes the state or a stored row, which a view cannot do.
        ("Object.assign", "Object.assign(t, { rank: 1 })"),
    ];
    let mut examples = BTreeMap::from(examples);
    let table = commonfabric_core_compiler::table::language();
    let mut accepted = vec![];
    for (owner, methods) in &table.standard {
        for method in methods.iter().filter(|(_, method)| method.writes) {
            let name = format!("{owner}.{}", method.0);
            let change = examples
                .remove(name.as_str())
                .unwrap_or_else(|| panic!("no example for {name}"));
            let collections =
                r#"names: string[], seen: Set<string>, counts: Map<string, string>, t: Task"#;
            let helper = format!(
                "const change = ({collections}): string => {{ {change}; return \"\"; }};\n"
            );
            let read = r#"[...names, "|", ...seen, "|", ...counts.keys()].join("")"#;
            for (place, helper, expression) in [
                ("view", "", format!("[{change}].length")),
                (
                    "function",
                    helper.as_str(),
                    "change(names, seen, counts, t)".into(),
                ),
            ] {
                let item = format!(
                    r#"const names: string[] = ["b", "a"]; const seen = new Set<string>(names); const counts = new Map<string, string>([["a", "b"]]);
                    return <div><b>{{{read}}}</b><i>{{kind(t.text)}}</i><b>{{String({expression})}}</b><cf-copy-button text={{{read}}} /></div>;"#
                );
                let Ok(mut tasks) = try_view_with(helper, &item, "a") else {
                    continue;
                };
                let found = columns(&mut tasks);
                assert_eq!(found[0].0, "ba|ba|a", "{name} in a {place}");
                assert_ne!(found[3].0, "ba|ba|a", "{name} in a {place}");
                accepted.push(format!("{name} in a {place}"));
            }
        }
    }
    // In a view the compiler accepts the methods of a `Map` and a `Set` only.
    let expected = [
        "Array.fill in a function",
        "Array.pop in a function",
        "Array.push in a function",
        "Array.reverse in a function",
        "Array.shift in a function",
        "Array.sort in a function",
        "Array.splice in a function",
        "Array.unshift in a function",
        "Map.delete in a view",
        "Map.delete in a function",
        "Map.set in a view",
        "Map.set in a function",
        "Set.add in a view",
        "Set.add in a function",
        "Set.delete in a view",
        "Set.delete in a function",
    ];
    assert_eq!(accepted, expected);
}

/// A public condition shows a private text through a function that can fail,
/// beside the property. The property depends on neither.
#[test]
fn a_property_moves_without_a_private_function_that_can_fail() {
    let copy = "<cf-copy-button text={String(t.rank)} />";
    let word = "<i>{strict(t.text)}</i>";
    for (item, seen) in [
        (
            format!("return <div>{{t.rank > 0 && <div>{word}{copy}</div>}}</div>;"),
            vec![true, false, true],
        ),
        (
            format!(
                "return <div><b>{{String(t.rank)}}</b>{{t.rank > 0 && <div>{word}{copy}</div>}}</div>;"
            ),
            vec![true, true, false, true],
        ),
        (
            format!(
                "return <div>{{t.rank > 0 && <div>{word}{{t.rank > 1 && <p>{word}{copy}</p>}}</div>}}</div>;"
            ),
            // The inner condition stays after the private text.
            vec![true, false, false, false, true],
        ),
    ] {
        assert_eq!(seen_by_others(&item, "a"), seen, "{item}");
    }
}

/// Each condition splits what is under it. The parts share only the conditions.
#[test]
fn nested_conditions_cost_about_the_same_with_the_property() {
    let cost = |property: &str| {
        let mut body = property.to_owned();
        for depth in 0..12 {
            body = format!(
                "{{t.rank > {} && <div><i>{{strict(t.text)}}</i>{body}</div>}}",
                depth - 12
            );
        }
        let item = format!("return <div>{body}</div>;");
        let (output, fuel) = view_of(&item, "a").measured_view();
        output.unwrap();
        fuel
    };
    let plain = cost("<p title={String(t.rank)} />");
    let split = cost("<cf-copy-button text={String(t.rank)} />");
    assert!(split < 2 * plain, "{split} {plain}");
}

/// Writes the body of a function that draws a task, at random.
struct Items {
    state: u64,
    /// The lists that an element can use where it stands.
    lists: Vec<&'static str>,
}

const PUBLIC: &[&str] = &[
    "String(t.rank)",
    "size(t.rank)",
    r#"names.join("")"#,
    r#"names.map((name) => name + "x").join("")"#,
    "[...names, String(t.rank)].join(\"\")",
    "top(names)",
    r#"l.join("")"#,
    "rank",
    "strict(String(t.rank))",
    r#"String(seen.has("a"))"#,
    "String([...seen, ...names].length)",
    r#"String(new Set(names).add("b").size)"#,
    r#"counts.get("a") ?? "-""#,
    "String(names.toSorted((a, b) => strict(a).length - b.length).length)",
];
/// Elements that use the list `LIST`. The first ones change it, or can fail where
/// a view takes it for changed.
const OF_A_LIST: &[&str] = &[
    "<b>{add(LIST)}</b>",
    "<b>{uniq(LIST)}</b>",
    "<COPY text={uniq(LIST)} />",
    "<BOARD roster={LIST} />",
    "<BOARD roster={LIST} />",
    r#"<b>{LIST.join("")}</b>"#,
    r#"<COPY text={LIST.join("")} />"#,
    "<COPY text={strict(LIST[0] ?? \"\")} />",
    "<BOARD roster={LIST.filter((one) => strict(one) !== one)} />",
];
const SHARED: &[&str] = &[
    "add(LIST)",
    "add(LIST)",
    "uniq(LIST)",
    r#"LIST.join("")"#,
    r#"String(seen.add("s").size)"#,
    r#"counts.set("a", "s").get("a") ?? "-""#,
];
/// These change a collection that others read.
const CHANGES: &[&str] = &[
    "add(names)",
    "add(l)",
    r#"String(seen.add("a").size)"#,
    r#"String(seen.delete("a"))"#,
    r#"counts.set("a", "x").get("a") ?? "-""#,
    r#"String(counts.delete("a"))"#,
    r#"names.map((name) => String(seen.add(name).size)).join("")"#,
    r#"String(names.filter((name) => counts.set("a", name).has("b")).length)"#,
    "String([names, names].toSorted((a, b) => add(a).length - b.length).length)",
];
const PRIVATE: &[&str] = &[
    "kind(t.text)",
    "t.text",
    "word",
    r#"(t.text === "a" ? "x" : "y")"#,
    "strict(t.text)",
    "({ word: kind(t.text), rank: size(t.rank) }).rank",
    "String(t.parent?.rank ?? 7)",
];
const CONDITIONS: &[&str] = &[
    "t.rank > 0",
    "t.rank > 9",
    "names.length > 1",
    r#"t.text === "a""#,
    r#"word === "b""#,
    "t.parent !== undefined",
];
const STATEMENTS: &[&str] = &[
    "",
    "",
    "",
    r#"if (t.rank > 9) throw new Error("x");"#,
    r#"if (t.text === "a") throw new Error("x");"#,
    "check(t.text);",
];
const NESTED: &[&str] = &[
    "check(t.text);",
    "strict(t.text);",
    r#"if (t.text === "a") throw new Error("x");"#,
    "check(String(t.rank));",
];

impl Items {
    /// A number below `limit`.
    fn below(&mut self, limit: usize) -> usize {
        // Knuth's generator, whose high bits are the better ones.
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.state >> 33) as usize % limit
    }

    fn one(&mut self, texts: &[&'static str]) -> &'static str {
        texts[self.below(texts.len())]
    }

    /// Elements, in which `<COPY` stands for one that takes public data only.
    fn elements(&mut self, depth: usize) -> String {
        let count = 1 + self.below(3);
        let elements = (0..count).map(|_| match self.below(if depth == 0 { 7 } else { 11 }) {
            0 | 1 => format!("<i>{{{}}}</i>", self.one(PRIVATE)),
            // What changes a collection keeps everything in its place.
            2 if self.below(8) == 0 => format!("<b>{{{}}}</b>", self.one(CHANGES)),
            2 if self.below(8) == 0 => {
                let statement = self.one(NESTED);
                self.each(statement, depth)
            }
            2 | 3 => format!("<b>{{{}}}</b>", self.one(PUBLIC)),
            4 | 5 => format!("<COPY text={{{}}} />", self.one(PUBLIC)),
            6 => self.of_a_list(OF_A_LIST),
            7 => {
                let condition = self.one(CONDITIONS);
                let elements = self.each("", depth);
                format!("{{{condition} && <div>{elements}</div>}}")
            }
            8 | 9 => {
                let condition = self.one(CONDITIONS);
                format!("{{{condition} && <div>{}</div>}}", self.elements(depth - 1))
            }
            _ => {
                let condition = self.one(CONDITIONS);
                let [yes, no] = [0; 2].map(|_| self.elements(depth - 1));
                format!("{{{condition} ? <div>{yes}</div> : <p>{no}</p>}}")
            }
        });
        elements.collect()
    }

    /// Elements for each of two constants, with a list of their own. A property and
    /// a private element can share a value, which can change a list.
    fn each(&mut self, statement: &str, depth: usize) -> String {
        let list = ["[n]", "names.map((name) => name + n)"][self.below(2)];
        self.lists.push("own");
        let shared = self.of_a_list(SHARED);
        let elements = self.elements(depth.saturating_sub(1));
        self.lists.pop();
        let uses = ["", "<COPY text={shared} /><i>{shared + kind(t.text)}</i>"][self.below(2)];
        format!(
            r#"{{["x", "y"].map((n) => {{ const own = {list}; const shared = {shared}; {statement} return <div>{uses}{elements}</div>; }})}}"#
        )
    }

    fn of_a_list(&mut self, texts: &[&'static str]) -> String {
        let list = self.below(self.lists.len());
        self.one(texts).replace("LIST", self.lists[list])
    }

    fn item(&mut self) -> String {
        format!(
            "const names: string[] = [String(t.rank)]; const all = s.tasks.map((x) => String(x.rank)); let l = names; const seen = new Set<string>(names); const counts = new Map<string, string>([[\"a\", \"b\"]]); const word = kind(t.text); const rank = size(t.rank); {} return <div>{}</div>;",
            self.one(STATEMENTS),
            self.elements(2)
        )
    }
}

type Columns = Option<Vec<(String, bool)>>;

/// The columns of a view whose properties for public data are written
/// `<COPY text=…/>`: with the button, and with a title in its place. A title
/// takes any data, so everything keeps its place. Gives nothing if the compiler
/// refuses the button, and no columns for a view that fails. If the other task is
/// `hidden`, which tasks there are is private.
fn with_and_without_order(item: &str, text: &str, hidden: bool) -> Option<[Columns; 2]> {
    let first = item.replace("COPY text", "cf-copy-button text");
    let ordered = try_tasks_with("", &first.replace("BOARD", "Board"), text).ok()?;
    let plain = item.replace("COPY text", "p title");
    let with_list = |element: &dyn Fn(&str) -> String| {
        let mut parts = plain.split("<BOARD roster={");
        let mut item = parts.next().unwrap().to_owned();
        for part in parts {
            let (list, after) = part.split_once("} />").unwrap();
            item += &(element(list) + after);
        }
        try_tasks_with("", &item, text).unwrap_or_else(|e| panic!("{item}: {e}"))
    };
    let shown = |mut tasks: Tasks| {
        if hidden {
            tasks.hide(4);
        }
        tasks.view().ok()?;
        Some(columns(&mut tasks))
    };
    // Only a guest takes a list. The compiler orders this one and the conditions
    // around it too, so the labels come from a title.
    let board = with_list(&|list| format!("<Board roster={{t.parent ? {list} : {list}}} />"));
    let title = with_list(&|list| format!("<p title={{{list}.join()}} />"));
    let mut plain = shown(board);
    let titles = shown(title);
    assert_eq!(plain.is_some(), titles.is_some(), "{item}");
    for (column, (_, public)) in plain.iter_mut().flatten().zip(titles.iter().flatten()) {
        column.1 = *public;
    }
    Some([shown(ordered), plain])
}

const FAILED: &str = "Reason(Error)";

/// Whether a column has a list, or one that a failure made unavailable.
fn is_list((value, _): &(String, bool)) -> bool {
    value.ends_with(';') || value == FAILED
}

/// Whether the order changed no value and took none from another person.
fn same_or_more(ordered: &Columns, plain: &Columns) -> bool {
    match (ordered, plain) {
        (Some(ordered), Some(plain)) => {
            let kept = |(ordered, plain): (&(String, bool), &(String, bool))| {
                // Nothing that a generated view shows is empty. A list from before a
                // condition is there if the condition is false or fails too, with
                // its own label. No element shows it then.
                let unseen = plain.0.is_empty() || plain.0 == FAILED && is_list(ordered);
                unseen && is_list(ordered)
                    || (unseen || ordered.0 == plain.0) && (ordered.1 || !plain.1)
            };
            ordered.len() == plain.len() && ordered.iter().zip(plain).all(kept)
        }
        (ordered, plain) => ordered.is_none() && plain.is_none(),
    }
}

/// The compiler writes out a callback over a list of constants, so a condition
/// can have statements under it.
#[test]
fn a_property_keeps_its_place_beside_statements_under_a_condition() {
    let rank = "<b>{String(t.rank)}</b>";
    let copy = "<COPY text={String(t.rank)} />";
    let word = "<i>{kind(t.text)}</i>";
    let each = |body: &str| {
        format!(r#"return <div>{rank}{{t.rank > 0 && ["x", "y"].map((n) => {{ {body} }})}}</div>;"#)
    };
    for item in [
        // The statement can end the row.
        each(&format!(
            r#"if (t.text === "a") throw new Error("a"); return <p>{word}{copy}</p>;"#
        )),
        each(&format!("check(t.text); return <p>{word}{copy}</p>;")),
        // Nothing else that the condition shows is private.
        each(&format!("check(t.text); return <p>{copy}</p>;")),
        each(&format!("strict(t.text); return <p>{rank}{copy}</p>;")),
        // The property reads a variable.
        each(&format!(
            r#"let out = n; return <p><COPY text={{out + "."}} />{word}</p>;"#
        )),
    ] {
        for text in ["a", "b", "z"] {
            let [ordered, plain] = with_and_without_order(&item, text, true).expect(&item);
            assert!(
                same_or_more(&ordered, &plain),
                "{item} {text}\n{ordered:?}\n{plain:?}"
            );
        }
    }
}

/// The order changes no value. Another person gets everything that they get
/// without it, and what they get tells them no more about the private text.
#[test]
fn the_order_of_a_generated_view_shows_in_no_value() {
    let mut items = Items {
        state: 20_261_225,
        lists: vec!["names", "all"],
    };
    let (mut ran, mut gained) = (0, 0);
    let mut wrong = Vec::new();
    for round in 0..1200 {
        let item = items.item();
        let hidden = round % 2 == 1;
        let [Some(first), Some(second)] = ["a", "z"].map(|text| {
            let [ordered, plain] = with_and_without_order(&item, text, hidden)?;
            if !same_or_more(&ordered, &plain) {
                wrong.push(format!("{text}: {item}\n  {ordered:?}\n  {plain:?}"));
            }
            Some([ordered, plain].map(|columns| {
                let public = columns
                    .into_iter()
                    .flatten()
                    // A list that nothing changed is public in any order, also if a
                    // private condition decided that.
                    .map(|column| (!is_list(&column) && column.1).then_some(column.0));
                public.collect::<Vec<_>>()
            }))
        }) else {
            // The compiler refuses the property under a private condition.
            continue;
        };
        ran += 1;
        gained += usize::from(first[0] != first[1]);
        if first[0] != second[0] && first[1] == second[1] {
            wrong.push(format!("{item}\n  {:?}\n  {:?}", first[0], second[0]));
        }
    }
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{:#?}", &wrong[..wrong.len().min(4)]);
    assert!(ran > 400 && gained > 15, "{ran} {gained}");
}

/// All rows share a private word and a public total. A button that uses only
/// the total does not wait for the word, which stands before it.
#[test]
fn a_shared_value_for_a_button_does_not_wait_for_a_private_one() {
    let item = |shown: &str| {
        format!(
            r#"const word = kind(s.tasks.map((u) => u.text).join("")); const total = size([1, 2, 3].length); return <div><i>{{word}}</i><cf-copy-button text={{{shown}}} /></div>;"#
        )
    };
    for text in ["a", "z"] {
        let columns =
            columns(&mut try_tasks_with("", &item("size(t.rank) + total"), text).unwrap());
        let public: Vec<_> = columns.iter().map(|(_, public)| *public).collect();
        assert_eq!(public, [false, true], "{columns:?}");
    }
}
