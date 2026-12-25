//! Counts the function calls that one paint of a list computes.

use super::row_labels::{PUBLIC, Tasks, private};
use commonfabric_core_exec::runtime::{CallCounts, RepeatedCalls};

const ROWS: u16 = 60;

/// The work for a row depends only on which of three texts it has.
const FUNCTIONS: &str = r#"
const spread = (text: string): string[] => {
    const parts: string[] = [];
    for (let i = 0; i < 40; i++) parts.push(text.slice(i % 5, i % 5 + 2));
    return parts;
};
const label = (text: string): string => {
    const parts = spread(text);
    parts.push("end");
    return parts.join("-");
};
"#;

fn tasks(functions: &str, list: &str) -> Tasks {
    let mut tasks = Tasks::with_functions(functions, list);
    for id in 0..ROWS {
        let label = if id % 6 == 0 { private() } else { PUBLIC };
        tasks.insert(
            id,
            label,
            ["first", "second", "third"][usize::from(id % 3)],
            None,
        );
    }
    tasks
}

/// Paints with and without a store of calls, and compares the two.
fn paint(tasks: &mut Tasks) -> (CallCounts, u64) {
    let calls = RepeatedCalls::default();
    let (expected, fuel) = tasks.paint(None, 1_000_000);
    assert_eq!(expected.as_ref().unwrap().len(), usize::from(ROWS));
    assert_eq!(tasks.paint(Some(&calls), 1_000_000), (expected, fuel));
    (calls.counts(), fuel)
}

#[test]
fn a_paint_computes_equal_calls_of_its_rows_once() {
    let mut tasks = tasks(
        FUNCTIONS,
        "{ list: s.tasks.map((t) => ({ shown: label(t.text), rank: t.rank })) }",
    );
    let (counts, fuel) = paint(&mut tasks);
    // Three public texts, and the private form of the first one.
    println!("{ROWS} rows: {counts:?} of {fuel} fuel");
    assert_eq!((counts.computed, counts.repeated), (2 * 4, 56));
    assert!(counts.repeated_fuel * 10 > fuel * 8);
}

/// A limit is reached at the same instruction, also within the first call that
/// would be a repeated one.
#[test]
fn a_paint_with_too_little_fuel_reaches_the_same_limit() {
    let mut tasks = tasks(
        FUNCTIONS,
        "{ list: s.tasks.map((t) => ({ shown: label(t.text), rank: t.rank })) }",
    );
    for fuel in (1..400_000).step_by(9973) {
        let calls = RepeatedCalls::default();
        assert_eq!(
            tasks.paint(Some(&calls), fuel),
            tasks.paint(None, fuel),
            "{fuel}"
        );
    }
}

/// The first search of a list pays for reading it, so the fuel of a call that
/// searches one depends on the calls before it.
#[test]
fn a_call_that_searches_a_list_of_rows_is_computed_each_time() {
    let functions = r#"
const place = (all: Task[], task: Task): number => {
    let sum = 0;
    for (let i = 0; i < 20; i++) sum += all.indexOf(task);
    return sum;
};
"#;
    let list = "{ list: s.tasks.map((t) => ({ at: place(s.tasks, t) + place(s.tasks, t) })) }";
    let (counts, _) = paint(&mut tasks(functions, list));
    assert_eq!(counts.repeated, 0, "{counts:?}");
}

#[test]
fn a_changed_row_is_not_taken_from_an_earlier_call() {
    let functions = format!(
        "{FUNCTIONS} const shown = (task: Task): string => label(task.text) + label(task.text);"
    );
    let mut tasks = tasks(
        &functions,
        "{ list: s.tasks.map((t) => ({ shown: shown(t) })) }",
    );
    let calls = RepeatedCalls::default();
    let first = tasks.paint(Some(&calls), 1_000_000);
    tasks.insert(1, PUBLIC, "changed", None);
    let second = tasks.paint(Some(&calls), 1_000_000);
    assert_ne!(first, second);
    assert_eq!(second, tasks.paint(None, 1_000_000));
}
