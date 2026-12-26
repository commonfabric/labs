//! Checks that what a page reads from private rows is only in the labels of
//! the values that use it.
use super::row_labels::{PUBLIC, Tasks, private, row_id};
use super::*;

/// A page over the private rows of `tasks` and the public rows of `open`.
fn page(body: &str) -> Tasks {
    pattern(&format!("[UI]: <main>{body}</main>"))
}

fn pattern(output: &str) -> Tasks {
    Tasks::of(&format!(
        r#"
import {{ pattern, type PatternState, UI }} from "@commonfabric/pattern-language";
interface Item {{ what: string; count: number }}
interface State {{ tasks: Item[]; open: Item[] }}
const names = (items: readonly Item[]): string => {{ let all = ""; for (const item of items) all += item.what; return all; }};
const first = (items: readonly Item[], count: number): Item[] => items.slice(0, count);
const copies = (items: readonly Item[]): {{ v: string }}[] => {{ const all: {{ v: string }}[] = []; for (const item of items) all.push({{ v: "x" }}); return all; }};
const size = (count: number): number => {{ for (let i = 0; i < 2; i = i + 1) if (count === i) return i; return count; }};
const sorted = (items: readonly Item[], other: readonly Item[]): Item[] => other.length > 1 ? items.toSorted((a, b) => a.count - b.count) : items.toSorted((a, b) => b.count - a.count);
const some = (items: readonly Item[]): {{ v: string }}[] => {{ if (items.length > 1) return [{{ v: "x" }}]; return []; }};
export const Work = pattern((s: PatternState<State>) => ({{ {output} }}));
"#
    ))
}

/// Adds rows with these counts to a collection. `label` covers that they exist.
fn fill(page: &mut Tasks, collection: &str, label: Label, counts: &[u16]) {
    let relation = page.collection(collection);
    let label = page.labels.intern(label).unwrap();
    page.world.existence.insert(relation, label.clone());
    for (index, &count) in counts.iter().enumerate() {
        let fields = page.plan.relations[&relation].fields.iter();
        let fields = fields.map(|(&field, definition)| {
            let value = match page.plan.types[definition.ty.ty.0 as usize] {
                TypeDef::Number => Value::Number(Number::new(count.into())),
                _ => Value::Text(format!("{collection}{count}").as_str().into()),
            };
            (field, Datum::new(value, label.clone()))
        });
        let row = Row {
            existence: label.clone(),
            fields: fields.collect(),
        };
        let id = row_id(index as u16 + 1);
        let key = RowKey { relation, id };
        page.world.partitions.insert(key.clone(), vec![1]);
        let order = (index as u64 + 1, label.clone());
        page.world.row_order.insert(key.clone(), order);
        page.world.rows.insert(key, row);
    }
}

fn filled(mut page: Tasks, private_counts: &[u16]) -> Tasks {
    fill(&mut page, "tasks", private(), private_counts);
    fill(&mut page, "open", PUBLIC, &[5, 6]);
    page
}

/// What another person may see of each row of the page's first query: the
/// values of the public columns, by row.
fn seen(body: &str, private_counts: &[u16]) -> Vec<Vec<String>> {
    let mut page = filled(page(body), private_counts);
    let public = page.labels.public();
    let output = page.view().unwrap_or_else(|_| panic!("{body}"));
    public_columns(&output, &public)
}

/// The public values of each row, by the labels of its columns alone. A value
/// inside a private list or record is not public.
fn public_columns(
    output: &commonfabric_core_exec::eval::QueryOutput,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Vec<Vec<String>> {
    fn collect(
        datum: &Datum,
        public: &commonfabric_core_kernel::TimedLabel,
        out: &mut Vec<String>,
    ) {
        if datum.label != *public {
            return;
        }
        match &*datum.value {
            Value::Record(fields) => fields.values().for_each(|d| collect(d, public, out)),
            Value::Array(items) => items.iter().for_each(|d| collect(d, public, out)),
            Value::Some(value) => collect(value, public, out),
            value => out.push(format!("{value:?}")),
        }
    }
    let row = |record: &Datum| {
        let mut values = vec![];
        match &*record.value {
            Value::Record(fields) => fields
                .values()
                .for_each(|column| collect(column, public, &mut values)),
            _ => collect(record, public, &mut values),
        }
        values
    };
    output.rows.iter().map(|shown| row(&shown.record)).collect()
}

const TOTAL: &str = "<p>{s.tasks.reduce((sum, t) => sum + t.count, 0)}</p>";
const COPY: &str = "<cf-copy-button text={names(s.open)} />";

#[test]
fn a_total_over_private_rows_leaves_the_other_values_of_a_page_public() {
    for (body, columns) in [
        // The button has a column that brings it, and one for its text.
        (format!("{TOTAL}{COPY}"), 2),
        (format!("{COPY}{TOTAL}"), 2),
        (format!("<p>{{s.tasks.length}}</p>{COPY}"), 2),
        // A text can show private data, so it stays in its place, and what
        // comes after a loop over private rows is private (LABEL-30).
        (format!("<p>{{s.open.length}}</p>{TOTAL}"), 1),
        (format!("{TOTAL}<p>{{s.open.length}}</p>"), 0),
        // A value that uses both kinds of rows is private.
        (
            format!("<p>{{s.tasks.length + s.open.length}}</p>{COPY}"),
            2,
        ),
        ("<p>{s.tasks.length + s.open.length}</p>".into(), 0),
    ] {
        let few = seen(&body, &[1]);
        assert_eq!(few.len(), 1, "{body}");
        assert_eq!(few[0].len(), columns, "{body}: {few:?}");
        for counts in [&[][..], &[2, 1], &[1, 2, 3]] {
            assert_eq!(seen(&body, counts), few, "{body}");
        }
    }
}

#[test]
fn a_total_over_private_rows_leaves_the_other_values_of_public_rows_public() {
    let body = "{s.open.map((o) => <div><p>{s.tasks.reduce((sum, t) => sum + t.count, 0)}</p><b>{o.what}</b></div>)}";
    let few = seen(body, &[1]);
    assert_eq!(few.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    for counts in [&[][..], &[2, 1], &[1, 2, 3]] {
        assert_eq!(seen(body, counts), few);
    }
}

#[test]
fn nothing_public_shows_how_many_private_rows_there_are_or_their_order() {
    for body in [
        // Each row stands for a private one.
        "{s.tasks.map((t) => <b>x</b>)}",
        "{s.tasks.toSorted((a, b) => a.count - b.count).map((t) => <b>x</b>)}",
        "{s.tasks.filter((t) => t.count > 1).map((t) => <b>x</b>)}",
        "{s.tasks.slice(0, 2).map((t) => <b>x</b>)}",
        "{s.tasks.map((t) => <b>{t.count > 1 ? \"x\" : \"y\"}</b>)}",
        // The private rows decide which public ones are here, or their order.
        "{s.open.filter((o) => s.tasks.some((t) => t.count === o.count)).map((o) => <b>{o.what}</b>)}",
        "{s.tasks.length > 1 && <b>{names(s.open)}</b>}",
        "<b>{s.open.find((o) => s.tasks.some((t) => t.count === o.count))?.what}</b>",
    ] {
        for counts in [&[1][..], &[2, 1], &[5, 6, 7]] {
            let shown = seen(body, counts);
            assert!(shown.iter().all(Vec::is_empty), "{body}: {shown:?}");
        }
    }
}

/// Such a value does not tell that the row is here. The label of the row does.
#[test]
fn a_public_value_of_the_page_stays_public_in_a_private_row() {
    for (body, columns) in [
        ("{s.tasks.map((t) => <b>{names(s.open)}</b>)}", 1),
        (
            "{s.open.filter((o) => s.tasks.length > 1).map((o) => <b>{names(s.open)}</b>)}",
            1,
        ),
        // The row has these from its own private fields.
        ("{s.tasks.map((t) => <b>{t.what}</b>)}", 0),
        ("{s.tasks.map((t) => <b>{names(s.open) + t.what}</b>)}", 0),
    ] {
        let mut page = filled(page(body), &[1, 2]);
        let public = page.labels.public();
        let output = page.view().unwrap_or_else(|_| panic!("{body}"));
        let shown = public_columns(&output, &public);
        assert_eq!(
            shown.iter().map(Vec::len).collect::<Vec<_>>(),
            [columns; 2],
            "{body}"
        );
        assert!(
            output.rows.iter().all(|row| *row.existence() != public),
            "{body}"
        );
    }
}

/// The public columns of each row of a list. The evaluator and the reference
/// interpreter have to agree on it.
fn listed(list: &str, private_counts: &[u16]) -> Vec<Vec<String>> {
    let mut page = filled(pattern(&format!("list: {list}")), private_counts);
    let public = page.labels.public();
    let output = page.list().unwrap_or_else(|_| panic!("{list}"));
    public_columns(&output, &public)
}

#[test]
fn a_computed_list_shows_only_what_does_not_depend_on_private_rows() {
    for (list, public_values) in [
        ("s.open.map((o) => ({ v: o.what }))", 2),
        ("s.open.map((o) => ({ v: o.what, n: s.tasks.length }))", 0),
        ("s.tasks.map((t) => ({ v: \"x\" }))", 0),
        // The private rows decide how many rows there are.
        ("first(s.open, s.tasks.length)", 0),
        ("copies(s.tasks)", 0),
        ("some(s.tasks)", 0),
        ("sorted(s.open, s.tasks)", 0),
        ("s.open.filter((o) => s.tasks.length > 1)", 0),
        ("[...s.tasks, ...s.open].map((o) => ({ v: 1 }))", 0),
    ] {
        for counts in [&[1][..], &[2, 1], &[1, 2, 3]] {
            let shown = listed(list, counts).concat();
            assert_eq!(shown.len(), public_values, "{list}: {shown:?}");
        }
    }
}

/// All rows share a private total and a public one. A button that uses only the
/// public one is public, although it stands after the other.
#[test]
fn a_public_total_that_a_property_uses_does_not_depend_on_a_private_one() {
    let body = |shown: &str| {
        format!(
            r#"{{s.open.map((o) => {{ const own = size(s.tasks.length); const all = size(s.open.length); return <div><p>{{size(own)}}</p><cf-copy-button text={{String({shown})}} /></div>; }})}}"#
        )
    };
    let few = seen(&body("size(o.count) + all"), &[1]);
    assert_eq!(few.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
    for counts in [&[][..], &[2, 1], &[1, 2, 3]] {
        assert_eq!(seen(&body("size(o.count) + all"), counts), few);
    }
}

/// A query inside a row does not make the result forget what the page read
/// before it.
#[test]
fn a_page_with_a_query_in_each_row_depends_on_the_private_rows_it_read_before() {
    let inner = "s.open.map((o) => s.open.filter((x) => x.count > o.count).length)";
    for (body, open) in [
        (format!("<b>{{{inner}.join(\"\")}}</b>"), true),
        (
            format!("<p>{{s.tasks.length}}</p><b>{{{inner}.join(\"\")}}</b>"),
            false,
        ),
        (
            format!("<b>{{{inner}.join(\"\")}}</b><p>{{s.tasks.length}}</p>"),
            false,
        ),
    ] {
        let mut page = filled(page(&body), &[1]);
        let public = page.labels.public();
        let output = page.view().unwrap_or_else(|_| panic!("{body}"));
        assert_eq!(output.existence == public, open, "{body}");
    }
}

/// Whether there is a result at all, and that a limit was reached, depend on
/// everything the page read.
#[test]
fn a_page_as_a_whole_depends_on_the_private_rows_it_reads() {
    let body = format!("{COPY}<p>{{s.tasks.length}}</p>");
    let mut few = filled(page(&body), &[1]);
    let public = few.labels.public();
    let (output, counts) = few.view_within(1_000_000);
    let output = output.unwrap_or_else(|_| panic!("{body}"));
    assert_eq!(public_columns(&output, &public).concat().len(), 2);
    assert_ne!(output.existence, public);

    let mut many = filled(page(&body), &[1, 2, 3, 4]);
    let mut private_limits = 0;
    for fuel in 0..counts.fuel_used {
        let (output, mut counts) = few.view_within(fuel);
        assert!(output.is_err(), "{fuel}");
        let limit = counts.take_failure_or_bound().unwrap();
        if limit.label != public {
            private_limits += 1;
            continue;
        }
        let (_, mut counts) = many.view_within(fuel);
        let public = many.labels.public();
        let same = counts.take_failure_or_bound().unwrap();
        assert_eq!(same.label, public, "{fuel}");
    }
    assert_ne!(private_limits, 0);
}

/// A function that can return early decides how many rows there are. The
/// compiler makes no such page, but the kernel accepts the plan.
#[test]
fn a_page_that_can_be_empty_shows_nothing_beside_a_private_total() {
    let body = format!("{COPY}{{s.tasks.length > 1 && <i>x</i>}}");
    let mut page = filled(page(&body), &[1]);
    let public = page.labels.public();
    let output = page.view().unwrap_or_else(|_| panic!("{body}"));
    assert_eq!(public_columns(&output, &public).concat().len(), 2);

    let functions = page.plan.functions.iter_mut();
    let of_page = |function: &&mut Function| {
        let instructions = &function.body.instructions;
        matches!(instructions.last(), Some(last) if matches!(last.operation, Operation::ArrayNew { .. }))
    };
    let body = &mut functions.filter(of_page).last().unwrap().body;
    let list = body.instructions.last().unwrap().result;
    let compares = |i: &Instruction| matches!(i.operation, Operation::NumberCompare { .. });
    let place = body.instructions.iter().position(compares).unwrap();
    let results = body.instructions[..=place].iter();
    let results = results.filter(|i| i.result.is_some()).count();
    let condition = ValueId((body.parameters.len() + results - 1) as u32);
    let arm = |instructions, exit| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                result: None,
                instructions,
                exit,
            },
        })
    };
    let empty = Instruction {
        result: list,
        operation: Operation::ArrayNew { elements: vec![] },
    };
    let value = Some(ValueId(0));
    let leaves = Instruction {
        result: None,
        operation: Operation::If {
            condition,
            yes: arm(vec![empty], Exit::Return { value }),
            no: arm(vec![], Exit::Yield { value: None }),
        },
    };
    body.instructions.insert(place + 1, leaves);
    for (counts, rows) in [(&[1][..], 1), (&[1, 2], 0)] {
        fill(&mut page, "tasks", private(), counts);
        let output = page.view().unwrap_or_else(|_| panic!("{counts:?}"));
        assert_eq!(output.rows.len(), rows);
        assert!(public_columns(&output, &public).concat().is_empty());
    }
}
