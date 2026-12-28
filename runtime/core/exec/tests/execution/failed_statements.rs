//! Checks what a statement of a view that can fail tells about a private value.
use super::public_first::{columns, try_tasks_with, try_view_with};

const FUNCTIONS: &str = r#"
const parsed = (text: string): number[] => JSON.parse(text);
const without = (text: string): string => { for (const one of [...text]) if (one === "z") throw new Error("z"); return text; };
const below = (text: string, rank: number): void => { if (rank > 9) throw new Error("rank"); };
const when = (text: string, names: string[]): string => { if (text === "a") names.push("a"); return ""; };
const order = (text: string, names: string[]): number => { if (text === "a") names.push("a"); return 1; };
const fail = (names: string[]): string => { names.push("a"); if (names.length < 9) throw new Error("few"); return ""; };
const longest = (a: string[], b: string[]): string => { let l = a; if (b.length > l.length) l = b; return l.join(""); };
const long = (text: string): void => { const all: string[] = []; all.push(text); if (all.length > 3) throw new Error("long"); };
const parse = (text: string): void => { parsed(text); };
const list = (text: string): string[] => { if (text === "z") throw new Error("z"); return [text]; };
const chars = (text: string): string[] => [...text];
const named = (names: string[]): void => { let all = names; if (all.length > 3) throw new Error("long"); };
const none = (): string[] => [];
const same = (names: string[]): string[] => { return names; };
const adds = (text: string, names: string[]): void => { same(names).push(strict(text)); };
const later = (text: string, names: string[]): void => { let one: string[] = []; for (let i = 0; i < 2; i++) { one.push(strict(text)); one = names; } };
const both = (names: string[]): void => { const box = { names, own: ["a"] }; box.own.push("a"); if (box.names.length > 3) throw new Error("long"); };
const held = (names: string[]): void => { const all: string[][] = []; all.push(names); if (all.length > 3) throw new Error("long"); };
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

/// Whether the row ends depends on public data only here, so the values stay
/// public, also if private ones stand before that statement. A list that such a
/// statement reads can need a private value.
#[test]
fn a_statement_on_public_values_after_a_private_one_takes_nothing_away() {
    let private = "const rank = size(t.rank); const word = kind(t.text);";
    for (statements, open) in [
        ("check(String(t.rank));", true),
        ("if (t.rank > 9) throw new Error(\"a\");", true),
        ("const names = [rank]; named(names); check(rank);", true),
        // The list changes only after the check.
        (
            r#"const seen = new Set<string>(); if (seen.size > 3) throw new Error("many"); seen.add(word);"#,
            true,
        ),
        (
            "const names = [rank]; named(names); const more = add(names);",
            true,
        ),
        ("check(String(t.rank)); check(word);", false),
        (
            r#"const names: string[] = [rank]; const low = when(t.text, names); named(names);"#,
            false,
        ),
        (
            r#"const seen = new Set<string>(); seen.add(word); if (seen.size > 2) throw new Error("a");"#,
            false,
        ),
        (
            r#"const seen = new Set<string>(); seen.add(word); check(String(seen.size)); seen.add(rank);"#,
            false,
        ),
    ] {
        let item = format!(
            "{private} {statements} return <div><b>{{rank}}</b><i>{{word}}</i><cf-copy-button text={{String(t.rank)}} /></div>;"
        );
        for text in ["b", "z"] {
            let columns = shown(&item, text);
            let public: Vec<_> = columns.iter().map(|(_, public)| *public).collect();
            assert_eq!(public, [open, false, open], "{statements} {text}");
        }
    }
}

/// Whether a statement can end the row does not depend on what a private value
/// put into a collection or a variable.
#[test]
fn a_collection_that_a_private_value_decides_tells_nothing_about_it() {
    for (statements, open) in [
        (
            r#"const seen = t.text === "a" ? new Set<string>() : undefined; if (seen !== undefined) seen.add("x");"#,
            true,
        ),
        (
            r#"const seen = t.text === "a" ? null : new Set<string>(); for (const one of [t.text]) if (seen !== null) seen.add(one);"#,
            true,
        ),
        (
            r#"const seen = new Map<string, Set<string>>([["a", new Set<string>()]]); const one = seen.get(t.text); if (one !== undefined) one.add("x");"#,
            true,
        ),
        // The statement in the loop is one of its own, and changes nothing else.
        (
            r#"const seen = new Set<string>(); for (const one of [t.text]) { if (strict(one) === "q") { kind(one); } seen.add("x"); }"#,
            false,
        ),
        (
            r#"const seen = new Set<string>(); for (const one of [t.text]) { if (strict(one) !== "q") { const own = new Set<string>(); own.add(one); } seen.add("x"); }"#,
            false,
        ),
        // It ends the loop only.
        (
            r#"const seen = new Set<string>(); for (const one of [t.text]) { if (strict(one) === "q") continue; seen.add("x"); }"#,
            true,
        ),
    ] {
        let item = format!(
            "const rank = size(t.rank); {statements} return <div><b>{{rank}}</b><i>{{t.text}}</i></div>;"
        );
        for text in ["a", "b", "z"] {
            let columns = shown(&item, text);
            let public = columns.iter().any(|(_, public)| *public);
            assert_eq!(public, open, "{item} {text} {columns:?}");
        }
    }
}

/// A list that nothing can change stays public beside a private condition that
/// reads it, holds it in another collection or gives it a second name.
#[test]
fn a_list_that_nothing_changes_stays_public() {
    let names = "const names: string[] = [String(t.rank)];";
    let groups = r#"const groups = [{ name: "x", members: names }];"#;
    for (statements, element) in [
        (
            groups,
            r#"{t.text === "a" && <b>{groups.toSorted((a, b) => a.name < b.name ? -1 : 1).map((g) => g.name).join("")}</b>}"#,
        ),
        (
            groups,
            r#"<b>{groups.filter((g) => g.name === t.text).length}</b>"#,
        ),
        ("", r#"<b>{longest(names, [t.text])}</b>"#),
        (
            r#"const box = { names, seen: new Set<string>() }; if (t.text === "a") box.seen.add("x");"#,
            "<b>{t.text}</b>",
        ),
        (
            r#"const map = new Map<string, string[]>([["k", names]]); if (t.text === "a") map.delete("k");"#,
            "<b>{t.text}</b>",
        ),
    ] {
        let item =
            format!("{names} {statements} return <div>{element}<Board roster={{names}} /></div>;");
        for text in ["a", "b"] {
            let columns = shown(&item, text);
            let last = columns.last().expect("a list");
            assert!(last.1 && last.0.ends_with(';'), "{item} {columns:?}");
        }
    }
}

/// A function that only checks its argument ends the row also if the argument
/// is not available, and if the function gives it another name or puts it into a
/// list of its own.
#[test]
fn a_check_of_an_unavailable_value_does_not_count_as_passed() {
    for (word, check) in [
        ("strict(t.text)", "check(word);"),
        ("strict(t.text)", "long(word);"),
        ("list(t.text)", "named(word);"),
        ("list(t.text)", "held(word);"),
        ("list(t.text)", "both(word);"),
        // It fails itself.
        (r#"chars(t.text === "z" ? "abcd" : "a")"#, "named(word);"),
        (
            "t.text",
            "for (const one of [...word]) { if (one === \"z\") check(\"a\"); seen.add(one); }",
        ),
    ] {
        let item = format!(
            "const seen = new Set<string>(); const word = {word}; {check} return <div><b>{{size(t.rank)}}</b></div>;"
        );
        let fails = shown(&item, "z");
        assert!(
            fails
                .iter()
                .all(|(value, public)| !public && value.contains("Reason")),
            "{fails:?}"
        );
        assert_eq!(shown(&item, "b").len(), 1);
    }
}

/// A function that adds to a list cannot end the row, also if it gets the list
/// from another function, or only from an earlier round of its loop.
#[test]
fn a_function_that_changes_a_list_by_another_way_takes_nothing_away() {
    for (add, shows) in [
        ("adds(t.text, names);", "qsb"),
        ("later(t.text, names);", "qsb"),
        (
            r#"if (t.rank > 0) { adds("c", names); adds(t.text, names); }"#,
            "qscsb",
        ),
        // The list comes from a function that gets none.
        (
            "const own = none(); adds(t.text, own); adds(t.text, names);",
            "qsb",
        ),
        // A copy of the outer list has the same inner one.
        (
            "const all = Array.from([names]); adds(t.text, all[0] ?? []);",
            "qsb",
        ),
        (
            "const all = [...[names]]; adds(t.text, all[0] ?? []);",
            "qsb",
        ),
        (
            "const [all] = Object.values({ names }); adds(t.text, all ?? []);",
            "qsb",
        ),
    ] {
        let item = format!(
            r#"const names: string[] = ["q"]; const rank = size(t.rank); {add} return <div><b>{{rank}}</b><i>{{names.join("")}}</i></div>;"#
        );
        let [passed, failed] = ["b", "z"].map(|text| shown(&item, text));
        assert_eq!(passed[1], (shows.into(), false), "{item}");
        assert!(failed[1].0.contains("Reason") && !failed[1].1, "{failed:?}");
        assert!(passed[0].1 && passed[0] == failed[0], "{item} {failed:?}");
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
        // The loop or a function in it can end the row. It then runs first, and
        // the property stays public if the loop reads public data only.
        (
            r#"for (const one of names) if (one === "") throw new Error("a");"#,
            "String(t.rank)",
            ("3", true),
        ),
        (
            "for (const one of names) { check(one); seen.add(one); }",
            "String(t.rank)",
            ("3", true),
        ),
        (
            "for (const one of [t.text]) { check(one); seen.add(one); }",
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

/// What is public of a row and of a page does not depend on the private text,
/// for each statement alone and for each two after each other. The columns show
/// values from before and after them, and a button for public data. No column
/// shows a list that a statement can change.
#[test]
fn two_statements_tell_nothing_about_a_private_value() {
    let start = r#"const rank = size(t.rank); const list: string[] = ["q"]; const seen = new Set<string>(["k"]); const map = new Map<string, string[]>([["k", list]]); const maybe = t.text === "a" ? new Set<string>() : undefined;"#;
    let statements = [
        "",
        "check(t.text);",
        "long(strict(t.text));",
        "parse(t.text);",
        "if (t.rank > 9) check(t.text);",
        "when(strict(t.text), list);",
        "when(t.text, map.get(t.text) ?? []);",
        r#"for (const one of [t.text]) if (one === "a") seen.add(one);"#,
        r#"for (const one of [t.text]) if (strict(one) === "a") map.delete("k");"#,
        r#"for (const one of list) { if (t.text === "a") break; seen.add(one); }"#,
        r#"for (const one of list) { if (strict(t.text) === "a") continue; seen.add(one); }"#,
        r#"for (const one of list) if (one === "none") check(t.text);"#,
        r#"for (const one of [t.text]) { if (strict(one) === "q") { kind(one); } seen.add("x"); }"#,
        r#"for (const one of [t.text]) { if (strict(one) !== "q") { const own = new Set<string>(); own.add(one); } seen.add("x"); }"#,
        r#"if (seen.has("k")) { seen.delete("k"); check(t.text); }"#,
        r#"if (maybe !== undefined) maybe.add("x");"#,
        r#"if (strict(t.text) !== "q" && maybe !== undefined) maybe.add("x");"#,
        r#"if (map.has(t.text)) seen.delete("k");"#,
        "map.set(strict(t.text), []);",
        r#"seen.add([strict(t.text)][0] ?? "");"#,
    ];
    let row =
        "<b>{rank}</b><b>{size(t.rank)}</b><i>{t.text}</i><cf-copy-button text={String(t.rank)} />";
    let mut open = 0;
    for first in statements {
        for second in statements {
            let item = format!("{start} {first} {second} return <div>{row}</div>;");
            let [a, b, z] = ["a", "b", "z"].map(|text| {
                let columns = shown(&item, text).into_iter();
                columns.filter(|(_, public)| *public).collect::<Vec<_>>()
            });
            assert_eq!(a, b, "{item}");
            assert_eq!(a, z, "{item}");
            open += usize::from(!a.is_empty());
        }
    }
    assert!(open > 150, "{open}");
}

/// A statement with a `throw` of its own ends the row also if its condition is
/// not available, although it could have changed something instead.
#[test]
fn a_condition_that_fails_before_a_throw_ends_the_row() {
    let check = r#"if (strict(t.text) === "sa") { throw new Error("a"); } else { seen.add("x"); }"#;
    let item = format!(
        "const seen = new Set<string>(); {check} return <div><b>{{size(t.rank)}}</b></div>;"
    );
    let [thrown, failed, passed] = ["a", "z", "b"].map(|text| shown(&item, text));
    assert_eq!(failed, thrown);
    assert!(failed[0].0.contains("Reason") && !failed[0].1, "{failed:?}");
    assert_eq!(passed, [("large".into(), false)]);
}

/// A list can have two names. A check that reads it by one sees what was added by
/// the other, also if a private value stands between them.
#[test]
fn a_check_sees_a_change_of_its_list_by_another_name() {
    for (added, read) in [("m", "l"), ("l", "m")] {
        for name in ["const", "let"] {
            for between in ["", "const word = kind(t.text);"] {
                let item = |most| {
                    format!(
                        r#"const l = ["x"]; {name} m = l; {between} add({added}); if ({read}.length > {most}) throw new Error("m"); return <div><i>{{{read}.join("")}}</i></div>;"#
                    )
                };
                assert!(shown(&item(1), "a").is_empty(), "{}", item(1));
                let expected = [("xa".to_owned(), true)];
                assert_eq!(shown(&item(2), "a"), expected, "{}", item(2));
            }
        }
    }
}
