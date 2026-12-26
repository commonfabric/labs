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
    let source = format!(
        r#"
import {{ type Confidential, type CurrentPrincipal, pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }}]>;
const kind = (text: string): string => {{ for (const one of [...text]) if (one === "a") return "a"; return "b"; }};
const add = (names: string[]): string => {{ names.push("a"); return String(names.length); }};
const check = (text: string): void => {{ if (text === "a") throw new Error("a"); }};
const size = (rank: number): string => {{ if (rank > 2) return "large"; return "small"; }};
interface Task {{ text: Private<string>; rank: number; parent?: Task }}
interface State {{ tasks: Task[] }}
export const Work = pattern((s: PatternState<State>) => ({{ [UI]: <main>{{s.tasks.map((t) => {{ {item} }})}}</main> }}));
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
    let fuel = [[word, copy], [copy, word]].map(|parts| {
        let item = format!("return <div>{}</div>;", parts.concat());
        let (output, fuel) = view_of(&item, "some text").measured_view();
        output.unwrap();
        fuel
    });
    assert_eq!(fuel[0], fuel[1]);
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
];
const PRIVATE: &[&str] = &[
    "kind(t.text)",
    "t.text",
    "word",
    r#"(t.text === "a" ? "x" : "y")"#,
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
            // A function that changes the list keeps everything in its place.
            2 if self.below(8) == 0 => "<b>{add(names)}</b>".into(),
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
            "const names: string[] = [String(t.rank)]; const word = kind(t.text); const rank = size(t.rank); {} return <div>{}</div>;",
            self.one(STATEMENTS),
            self.elements(2)
        )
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
            let ordered = item.replace("COPY text", "cf-copy-button text");
            let ordered = columns(&mut try_view_of(&ordered, text).ok()?);
            // A title takes any data, so it keeps its place.
            let plain = columns(&mut view_of(&item.replace("COPY text", "p title"), text));
            let kept = |(ordered, plain): (&(String, bool), &(String, bool))| {
                ordered.0 == plain.0 && (ordered.1 || !plain.1)
            };
            if ordered.len() != plain.len() || !ordered.iter().zip(&plain).all(kept) {
                wrong.push(format!("{text}: {item}\n  {ordered:?}\n  {plain:?}"));
            }
            Some([ordered, plain].map(|columns| {
                let public = columns
                    .into_iter()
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
