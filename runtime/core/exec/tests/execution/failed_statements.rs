//! Checks what a statement of a view that can fail tells about a private value.
use super::public_first::{columns, try_tasks_with, try_view_with};

const FUNCTIONS: &str = r#"
const parsed = (text: string): number[] => JSON.parse(text);
const without = (text: string): string => { for (const one of [...text]) if (one === "z") throw new Error("z"); return text; };
const below = (text: string, rank: number): void => { if (rank > 9) throw new Error("rank"); };
const when = (text: string, names: string[]): string => { if (text === "a") names.push("a"); return ""; };
const order = (text: string, names: string[]): number => { if (text === "a") names.push("a"); return 1; };
const fail = (names: string[]): string => { names.push("a"); if (names.length < 9) throw new Error("few"); return ""; };
const parse = (text: string): void => { parsed(text); };
const few = (numbers: number[], rank: number): void => { if (rank > 9) throw new Error("rank"); };
"#;

/// The columns of the task, or nothing if the row or the view has none.
fn shown(item: &str, text: &str) -> Vec<(String, bool)> {
    let mut view = try_view_with(FUNCTIONS, item, text).unwrap_or_else(|e| panic!("{item}: {e}"));
    if view.view().is_err() {
        return vec![];
    }
    columns(&mut view)
}

/// What another person gets is the same for a private text with which the
/// statement fails and for one with which it does not.
#[test]
fn a_statement_that_can_fail_tells_nothing_about_a_private_value() {
    let rank = "<b>{size(t.rank)}</b>";
    for (statement, fails, passes) in [
        ("check(t.text);", "a", "z"),
        (r#"if (t.text === "a") throw new Error("a");"#, "a", "z"),
        (
            r#"if (t.rank > 0) { if (t.text === "a") throw new Error("a"); }"#,
            "a",
            "z",
        ),
        ("parse(t.text);", "a", "[1]"),
        // One value for all rows, which another function computes.
        (
            r#"check(without(s.tasks.map((u) => u.text).join("")));"#,
            "z",
            "b",
        ),
        // The function does not read the text, but does not run without it.
        (
            r#"below(without(s.tasks.map((u) => u.text).join("")), t.rank);"#,
            "z",
            "b",
        ),
        ("few(parsed(t.text), t.rank);", "a", "[1]"),
        ("for (const u of s.tasks) check(u.text);", "a", "z"),
    ] {
        for item in [
            format!("{statement} return <div>{rank}</div>;"),
            format!("const rank = size(t.rank); {statement} return <div><b>{{rank}}</b></div>;"),
            format!("{statement} return <div>{rank}<i>{{t.text}}</i></div>;"),
        ] {
            let public = |text| {
                let columns = shown(&item, text).into_iter();
                columns.filter(|(_, public)| *public).collect::<Vec<_>>()
            };
            assert_eq!(public(fails), public(passes), "{item}");
        }
    }
}

/// One function computes what all rows share. A statement in it that depends on
/// a private value takes the public values of every row.
#[test]
fn a_statement_that_all_rows_share_tells_nothing_about_a_private_value() {
    for (statement, open) in [
        ("", true),
        ("for (const u of s.tasks) check(String(u.rank));", true),
        ("for (const u of s.tasks) check(u.text);", false),
        // Only the value is shared. The function of the row does not read it, but
        // does not run without it.
        (
            r#"below(without(s.tasks.map((u) => u.text).join("")), t.rank);"#,
            false,
        ),
    ] {
        let item = format!(
            r#"const ranks = s.tasks.map((u) => String(u.rank)).join(""); {statement} return <div><b>{{size(t.rank)}}</b><i>{{ranks}}</i></div>;"#
        );
        let mut view = try_tasks_with(FUNCTIONS, &item, "b").unwrap();
        let columns = columns(&mut view);
        let public: Vec<_> = columns.iter().map(|(_, public)| *public).collect();
        assert_eq!(public, [open; 2], "{item} {columns:?}");
        // The row does not exist without them.
        let row = view.view().unwrap().rows.remove(0).record;
        assert_eq!(row.label == view.labels.public(), open, "{item}");
    }
}

/// A list that an expression under a private condition can change shows nothing
/// about the condition, whether or not it changed.
#[test]
fn a_list_tells_nothing_about_the_condition_of_a_change() {
    let names = "const names: string[] = [String(t.rank)];";
    let board = "<Board roster={names} />";
    for change in [
        r#"{t.text === "a" && <b>{add(names)}</b>}"#,
        // The failure makes the list unavailable.
        r#"{t.text === "a" && <b>{fail(names)}</b>}"#,
        "<b>{when(t.text, names)}</b>",
        r#"<b>{[t.text].filter((text) => text === "a" && add(names) !== "").length}</b>"#,
        r#"<b>{[{ text: t.text, names }, { text: "b", names }].toSorted((a, b) => order(a.text, a.names)).length}</b>"#,
    ] {
        for body in [
            format!("{change}{board}"),
            format!("{board}{change}"),
            format!("{{t.rank > 0 && {board}}}{change}"),
        ] {
            let item = format!("{names} return <div>{body}</div>;");
            let public = |text| {
                let columns = shown(&item, text).into_iter();
                let lists = columns.filter(|(value, public)| *public && value.ends_with(';'));
                lists.count()
            };
            assert_eq!([public("a"), public("z")], [0, 0], "{item}");
        }
    }
    // Nothing under the condition can change the list, or nothing is private.
    for other in [
        r#"{t.text === "a" && <b>{names.join("")}</b>}"#,
        // This function fails, but it only changes a copy.
        r#"{t.text === "a" && <b>{uniq(names)}</b>}"#,
        "<b>{kind(t.text)}</b>",
        r#"{t.rank > 0 && <b>{add(names)}</b>}<i>{kind(t.text)}</i>"#,
    ] {
        let item = format!("{names} return <div>{other}{board}</div>;");
        for text in ["a", "z"] {
            let last = shown(&item, text).pop().expect("a list");
            assert!(last.1 && last.0.ends_with(';'), "{item} {last:?}");
        }
    }
}

/// A statement that depends on public values only takes nothing away, and
/// neither does a private value that cannot end the row.
#[test]
fn the_values_of_a_row_stay_public_beside_a_statement_on_public_values() {
    let row = "return <div><b>{rank}</b><i>{word}</i></div>;";
    for (statements, expected) in [
        (
            "const rank = size(t.rank); check(String(t.rank)); const word = kind(t.text);",
            [true, false],
        ),
        (
            "const rank = size(t.rank); const word = kind(t.text); strict(t.text);",
            [true, false],
        ),
    ] {
        for text in ["a", "z"] {
            let columns = shown(&format!("{statements} {row}"), text);
            let public: Vec<_> = columns.iter().map(|(_, public)| *public).collect();
            assert_eq!(public, expected, "{statements} {text}");
        }
    }
}

/// A loop that fills a collection cannot end the row. If the collection is not
/// available, it stays so. The values beside it tell nothing then, and stay
/// public.
#[test]
fn a_loop_that_fills_a_collection_takes_nothing_away() {
    let row = "return <div><b>{rank}</b><i>{String(seen.size)}</i><p>{String(t.rank)}</p></div>;";
    let fill = r#"for (const one of [...t.text]) if (one === "a") seen.add(one);"#;
    for (seen, shows) in [
        ("new Set<string>()", true),
        ("new Set<string>([strict(\"z\")])", false),
    ] {
        let item = format!("const rank = size(t.rank); const seen = {seen}; {fill} {row}");
        for (text, size) in [("a", "1"), ("b", "0")] {
            let columns = shown(&item, text);
            let public: Vec<_> = columns.iter().map(|(_, public)| *public).collect();
            assert_eq!(columns.len(), 3, "{item}");
            assert!(public[0], "{item} {columns:?}");
            assert!(!public[1], "{item} {columns:?}");
            assert_eq!(columns[1].0 == size, shows, "{item} {columns:?}");
        }
    }
    // With a check in the loop, the row can end there.
    let fill = "for (const one of [...t.text]) { check(one); seen.add(one); }";
    let item = format!("const rank = size(t.rank); const seen = new Set<string>(); {fill} {row}");
    assert!(shown(&item, "a").iter().all(|(_, public)| !public));
    assert!(
        shown(&item, "b").iter().all(|(_, public)| !public),
        "{item}"
    );
}

/// Such a loop does not keep a property for public data behind a private
/// condition, unless the property needs what the loop fills.
#[test]
fn a_property_moves_beside_a_loop_that_fills_a_collection() {
    let start = r#"const names: string[] = [String(t.rank)]; const seen = new Set<string>();"#;
    let private = "<i>{kind(t.text)}</i>";
    for (statement, value, expected) in [
        (
            "for (const one of names) seen.add(one);",
            "String(t.rank)",
            ("3", true),
        ),
        (
            "for (const one of names) seen.add(one);",
            "String(seen.size)",
            ("1", false),
        ),
        (
            "for (const one of [t.text]) seen.add(one);",
            "String(t.rank)",
            ("3", true),
        ),
        // The loop or a function in it can end the row.
        (
            r#"for (const one of names) if (one === "") throw new Error("a");"#,
            "String(t.rank)",
            ("3", false),
        ),
        (
            "for (const one of names) { check(one); seen.add(one); }",
            "String(t.rank)",
            ("3", false),
        ),
    ] {
        let item = format!(
            "{start} {statement} return <div>{private}<cf-copy-button text={{{value}}} /></div>;"
        );
        let last = shown(&item, "b").pop().expect(&item);
        assert_eq!((last.0.as_str(), last.1), expected, "{item}");
    }
}
