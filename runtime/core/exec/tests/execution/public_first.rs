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
fn try_view_with(functions: &str, item: &str, text: &str) -> Result<Tasks, String> {
    let source = format!(
        r#"
import {{ type Confidential, type CurrentPrincipal, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }}]>;
const kind = (text: string): string => {{ for (const one of [...text]) if (one === "a") return "a"; return "b"; }};
const add = (names: string[]): string => {{ names.push("a"); return String(names.length); }};
const check = (text: string): void => {{ if (text === "a") throw new Error("a"); }};
const size = (rank: number): string => {{ if (rank > 2) return "large"; return "small"; }};
const strict = (text: string): string => {{ if (text === "z") throw new Error("z"); return "s" + text; }};
interface Task {{ text: Private<string>; rank: number; parent?: Task }}
interface State {{ tasks: Task[] }}
{functions}export const Work = pattern((s: PatternState<State>) => ({{ [UI]: <main>{{s.tasks.map((t) => {{ {item} }})}}</main> }}));
"#
    );
    let mut tasks = Tasks::with_plan(*try_compile_pattern(&source)?);
    tasks.insert(3, private(), text, Some(4));
    tasks.insert(4, private(), "parent", None);
    tasks.hide(4);
    Ok(tasks)
}

/// Each column of the task, and whether everyone may read it.
fn columns(tasks: &mut Tasks) -> Vec<(String, bool)> {
    let public = tasks.labels.public();
    let row = tasks.view().unwrap().rows.remove(0).record;
    let shown = |datum: &Datum| {
        let value = match &*datum.value {
            Value::Text(text) => String::from_utf16(&text.to_utf16()).unwrap(),
            value => format!("{value:?}"),
        };
        (value, datum.label == public)
    };
    match &*row.value {
        Value::Record(fields) => fields.values().map(shown).collect(),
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
}

const PUBLIC: &[&str] = &[
    "String(t.rank)",
    "size(t.rank)",
    r#"names.join("")"#,
    r#"names.map((name) => name + "x").join("")"#,
    "[...names, String(t.rank)].join(\"\")",
    "rank",
    "strict(String(t.rank))",
    r#"String(seen.has("a"))"#,
    "String([...seen, ...names].length)",
    r#"String(new Set(names).add("b").size)"#,
    r#"counts.get("a") ?? """#,
    "String(names.toSorted((a, b) => strict(a).length - b.length).length)",
];
/// These change a collection that others read.
const CHANGES: &[&str] = &[
    "add(names)",
    r#"String(seen.add("a").size)"#,
    r#"String(seen.delete("a"))"#,
    r#"counts.set("a", "x").get("a") ?? """#,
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
        let elements = (0..count).map(|_| match self.below(if depth == 0 { 6 } else { 9 }) {
            0 | 1 => format!("<i>{{{}}}</i>", self.one(PRIVATE)),
            // What changes a collection keeps everything in its place.
            2 if self.below(8) == 0 => format!("<b>{{{}}}</b>", self.one(CHANGES)),
            2 if self.below(8) == 0 => {
                let statement = self.one(NESTED);
                let elements = self.elements(depth.saturating_sub(1));
                format!(
                    r#"{{["x", "y"].map((n) => {{ {statement} return <div>{elements}</div>; }})}}"#
                )
            }
            2 | 3 => format!("<b>{{{}}}</b>", self.one(PUBLIC)),
            4 | 5 => format!("<COPY text={{{}}} />", self.one(PUBLIC)),
            6 | 7 => {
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

    fn item(&mut self) -> String {
        format!(
            "const names: string[] = [String(t.rank)]; const seen = new Set<string>(names); const counts = new Map<string, string>([[\"a\", \"b\"]]); const word = kind(t.text); const rank = size(t.rank); {} return <div>{}</div>;",
            self.one(STATEMENTS),
            self.elements(2)
        )
    }
}

type Columns = Option<Vec<(String, bool)>>;

/// The columns of a view whose properties for public data are written
/// `<COPY text=…/>`: with the button, and with a title in its place. A title
/// takes any data, so everything keeps its place. Gives nothing if the compiler
/// refuses the button, and no columns for a view that fails.
fn with_and_without_order(item: &str, text: &str) -> Option<[Columns; 2]> {
    let ordered = try_view_of(&item.replace("COPY text", "cf-copy-button text"), text).ok()?;
    let plain = view_of(&item.replace("COPY text", "p title"), text);
    Some([ordered, plain].map(|mut tasks| {
        tasks.view().ok()?;
        Some(columns(&mut tasks))
    }))
}

/// Whether the order changed no value and took none from another person.
fn same_or_more(ordered: &Columns, plain: &Columns) -> bool {
    match (ordered, plain) {
        (Some(ordered), Some(plain)) => {
            let kept = |(ordered, plain): (&(String, bool), &(String, bool))| {
                ordered.0 == plain.0 && (ordered.1 || !plain.1)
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
            let [ordered, plain] = with_and_without_order(&item, text).expect(&item);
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
    let mut items = Items { state: 20_261_225 };
    let (mut ran, mut gained) = (0, 0);
    let mut wrong = Vec::new();
    for _ in 0..400 {
        let item = items.item();
        let [Some(first), Some(second)] = ["a", "z"].map(|text| {
            let [ordered, plain] = with_and_without_order(&item, text)?;
            if !same_or_more(&ordered, &plain) {
                wrong.push(format!("{text}: {item}\n  {ordered:?}\n  {plain:?}"));
            }
            Some([ordered, plain].map(|columns| {
                let public = columns
                    .into_iter()
                    .flatten()
                    .map(|(value, public)| public.then_some(value));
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
    assert!(ran > 300 && gained > 15, "{ran} {gained}");
}
