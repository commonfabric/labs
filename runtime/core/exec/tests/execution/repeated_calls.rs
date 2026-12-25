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
    println!("{ROWS} rows: {counts:?} of {fuel} fuel");
    // The function of each row reads the row, so only its first call counts.
    // The two functions that it calls run for three public texts and for the
    // private form of the first one. Without a store each runs for every row.
    let rows = u64::from(ROWS);
    assert_eq!((counts.computed, counts.repeated), (1 + 2 * 4, rows - 4));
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

/// The rows can change while the reference to them stays the same.
#[test]
fn a_function_that_reads_a_row_is_computed_each_time() {
    let functions = format!(
        "{FUNCTIONS}
const first = (all: Task[]): string => {{
    let shown = \"\";
    for (const task of all) {{ shown = label(task.text); break; }}
    return shown;
}};"
    );
    let list = "{ list: s.tasks.map((t) => ({ shown: first(s.tasks) + first(s.tasks) })) }";
    let mut tasks = tasks(&functions, list);
    let (counts, _) = paint(&mut tasks);
    // The call of `label` within `first` is a repeated one. It would not run
    // if `first` were.
    assert_eq!(counts.repeated, 2 * u64::from(ROWS) - 1);

    let calls = RepeatedCalls::default();
    let before = tasks.paint(Some(&calls), 1_000_000);
    tasks.insert(0, PUBLIC, "changed", None);
    let after = tasks.paint(Some(&calls), 1_000_000);
    assert_ne!(before, after);
    assert_eq!(after, tasks.paint(None, 1_000_000));
}
