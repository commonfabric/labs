//! The part of a list callback that does not depend on the row runs once.

use super::*;
use commonfabric_core_ir::plan::{LibraryOpId, Operator, QueryArgument, QueryNode};
use commonfabric_core_oplib::{collections::Family, profile::BootstrapLibraryOp};
use commonfabric_core_reference::plan_exec as reference;
use std::collections::BTreeMap;

const HEAD: &str = r#"
    import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
    interface Part { id: number; amount: number }
    interface Mark { id: number; part: number }
    interface Item { n: number; group: number }
    interface Group { n: number; group: number }
    function need(parts: readonly Part[], id: number): number {
        const found = parts.find(p => p.id === id);
        if (!found) throw new Error("missing");
        return found.amount;
    }
    function total(parts: readonly Part[]): number {
        let sum = 0;
        for (const part of parts) sum += part.amount;
        return sum;
    }
    function above(amounts: readonly number[], limit: number): number {
        let count = 0;
        for (const amount of amounts) if (amount > limit) count += 1;
        return count;
    }
    function priced(parts: readonly Part[]): number {
        let count = 0;
        for (const part of parts) {
            if (part.amount === 20) continue;
            if (part.amount < 5) break;
            count++;
        }
        return count;
    }
    function steps(n: number): number {
        let count = 0;
        do {
            count++;
            if (count > n) break;
        } while (true);
        return count;
    }
    function add(list: number[], value: number): number {
        list.push(value);
        return list.length;
    }
    function place(items: readonly Item[], item: Item): number {
        return items.indexOf(item) + 1;
    }
    type State = {
        items: Item[]; marks: Mark[]; parts: Part[]; groups: Group[]; open: boolean;
        config: { sizes: number[] };
    };
"#;

/// Each mark looks for its part, so this value costs marks times parts.
const NAMED: &str = "const named = s.marks.map(m => ({
    id: m.id, amount: s.parts.find(p => p.id === m.part)?.amount ?? 0,
}));";

const USE: &str = "(named.find(m => m.id === r.group)?.amount ?? 0)";

pub(super) struct List {
    pub(super) app: Survey,
    pub(super) query: QueryId,
}

pub(super) fn board(body: &str, ui: &str, view: &str) -> List {
    let app = Survey::source(&format!(
        "{HEAD}
        export const Board = pattern((s: PatternState<State>) => {{
            {body}
            return {{ [UI]: <div>{ui}</div> }};
        }});"
    ));
    let path = format!("{}.[UI]{view}", app.root);
    let view = app.lock.views.active.get(&path);
    let view = ViewId(*view.unwrap_or_else(|| panic!("{path}: {:?}", app.lock.views.active)));
    let query = app.plan.views[&view].query;
    List { app, query }
}

impl List {
    fn fill(&mut self, items: u8, parts: u8) {
        let app = &mut self.app;
        app.set_input("open", Value::Bool(true));
        for i in 0..items {
            let fields = [
                ("n", app.value(number(f64::from(i)))),
                ("group", app.value(number(f64::from(i % 4)))),
            ];
            app.supply("items", i + 2, &fields);
        }
        for i in 0..4 {
            let fields = [
                ("id", app.value(number(f64::from(i)))),
                ("part", app.value(number(f64::from(i)))),
            ];
            app.supply("marks", i + 100, &fields);
            let fields = [
                ("n", app.value(number(f64::from(i)))),
                ("group", app.value(number(f64::from(i)))),
            ];
            app.supply("groups", i + 110, &fields);
        }
        // The marks refer to the last parts, so every lookup reads them all.
        for i in 0..parts {
            let id = f64::from(parts - i) - 1.;
            let fields = [
                ("id", app.value(number(id))),
                ("amount", app.value(number(10. * id))),
            ];
            app.supply("parts", i + 120, &fields);
        }
    }

    pub(super) fn fuel(&mut self) -> u64 {
        let mut counts = EvalCounters::default();
        self.app.query_output(self.query, &mut counts);
        counts.fuel_used
    }

    pub fn rows(&mut self) -> Vec<Datum> {
        self.app.query(self.query)
    }

    /// Runs the same query in the interpreter that repeats all work per row.
    fn reference(&mut self) -> reference::Run {
        let world = reference_world(&self.app);
        let clearance = Clearance::new(
            &make_principal(0, &[Atom::User("alice".into())]),
            &[],
            MemoPosition::default(),
            None,
        );
        let library = [
            (BootstrapLibraryOp::ArrayIndexOf, "indexOf"),
            (BootstrapLibraryOp::ArrayLastIndexOf, "lastIndexOf"),
        ]
        .map(|(op, name)| {
            let operation = reference::LibraryOp::Collection(Family::Array, name);
            (LibraryOpId(op as u32), operation)
        });
        let environment = reference::Environment {
            delegate: None,
            origin: Default::default(),
            world: &world,
            clearance: &clearance,
            reader: None,
            library: &BTreeMap::from(library),
            identity: &SpaceIdentity::new(&[8; 32]),
            ingress: 0,
        };
        let labels = &mut self.app.labels;
        let plan = &self.app.plan;
        reference::interpret_query(plan, self.query, vec![], &environment, labels, 10_000_000)
            .unwrap()
    }

    /// Compares each row's value and label with the reference interpreter's. The
    /// label of a whole row is wider here: it has everything that the function of
    /// the row read (LABEL-118).
    pub(super) fn assert_matches_reference(&mut self) {
        let expected = self.reference().result.unwrap();
        let reference::Value::Array(expected) = &*expected.value else {
            panic!("{expected:?}")
        };
        let rows = self.rows();
        assert_eq!(rows.len(), expected.len());
        for (row, expected) in rows.iter().zip(expected) {
            let mut row = reference_value(row);
            let wide = self.app.labels.join_ids(&row.label, &expected.label);
            assert_eq!(wide.unwrap(), row.label);
            row.label = expected.label.clone();
            assert_eq!(&row, expected);
        }
    }

    fn label_parts(&mut self, user: &str) -> TimedLabel {
        let label = self
            .app
            .labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(user.into())]],
                integrity: vec![],
            })
            .unwrap();
        let relation = self.app.relation("parts");
        for (key, row) in self.app.world.rows.iter_mut() {
            if key.relation == relation {
                for field in row.fields.values_mut() {
                    field.label = label.clone();
                }
            }
        }
        label
    }
}

fn reference_world(app: &Survey) -> reference::World {
    let world = &app.world;
    let key = |key: &RowKey| reference::RowKey {
        relation: key.relation,
        id: key.id,
    };
    reference::World {
        existence: world
            .existence
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect(),
        policies: world
            .policies
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect(),
        field_labels: world
            .field_labels
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect(),
        rows: world
            .rows
            .iter()
            .map(|(k, row)| {
                let fields = row.fields.iter().map(|(id, v)| (*id, reference_value(v)));
                let row = reference::Row {
                    existence: row.existence.clone(),
                    fields: fields.collect(),
                };
                (key(k), row)
            })
            .collect(),
        inputs: world
            .inputs
            .iter()
            .filter_map(|(id, (row, field))| {
                let value = world.rows.get(row)?.fields.get(field)?;
                Some((*id, reference_value(value)))
            })
            .collect(),
        ..Default::default()
    }
}

fn reference_value(datum: &Datum) -> reference::Datum {
    let value = match &*datum.value {
        Value::Undefined => reference::Value::Undefined,
        Value::Bool(value) => reference::Value::Bool(*value),
        Value::Int(value) => reference::Value::Int(*value),
        Value::Number(value) => reference::Value::Number(*value),
        Value::Text(value) => reference::Value::Text(value.clone()),
        Value::Some(value) => reference::Value::Some(reference_value(value)),
        Value::Array(values) => {
            reference::Value::Array(values.iter().map(reference_value).collect())
        }
        Value::Record(fields) => reference::Value::Record(
            fields
                .iter()
                .map(|(id, value)| (*id, reference_value(value)))
                .collect(),
        ),
        value => panic!("no reference value for {value:?}"),
    };
    reference::Datum::new(value, datum.label.clone())
}

struct Case {
    name: &'static str,
    body: String,
    ui: String,
    /// The list's template. A nested list follows the one that contains it.
    view: &'static str,
    /// The first value of each row, for six items and five parts.
    shown: &'static [&'static str],
}

/// Callbacks that use a value whose cost grows with `parts`.
fn cases() -> Vec<Case> {
    const JOINED: &[&str] = &["0", "10", "20", "30", "0", "10"];
    let case = |name, body: &str, rows: &str, shown| Case {
        name,
        body: body.into(),
        ui: format!("<ul>{{{rows}}}</ul>"),
        view: "/list/0",
        shown,
    };
    vec![
        case(
            "a value above the list",
            NAMED,
            &format!("s.items.map(r => <li>{{{USE}}}</li>)"),
            JOINED,
        ),
        case(
            "a value inside the callback",
            "",
            &format!("s.items.map(r => {{ {NAMED} return <li>{{{USE}}}</li>; }})"),
            JOINED,
        ),
        case(
            "a filter",
            NAMED,
            "s.items.filter(r => named.some(m => m.amount === r.n)).map(r => <li>{r.n}</li>)",
            &["0"],
        ),
        case(
            "a filter by equality",
            "const last = s.parts.filter(p => p.id < 3).length;",
            "s.items.filter(r => r.n === last).map(r => <li>{r.n}</li>)",
            &["3"],
        ),
        case(
            "a computed list",
            &format!("{NAMED} const shown = s.items.map(r => ({{ value: {USE} }}));"),
            "shown.map(r => <li>{r.value}</li>)",
            JOINED,
        ),
        case(
            "a variable",
            "let sum = total(s.parts);",
            "s.items.map(r => <li>{sum + r.n}</li>)",
            &["100", "101", "102", "103", "104", "105"],
        ),
        case(
            "a loop that a jump ends",
            "",
            "s.items.map(r => <li>{priced(s.parts) + r.n}</li>)",
            &["3", "4", "5", "6", "7", "8"],
        ),
        case(
            "a loop of the row after a shared loop",
            "",
            "s.items.map(r => <li>{priced(s.parts) + steps(r.n)}</li>)",
            &["4", "5", "6", "7", "8", "9"],
        ),
        case(
            "a condition in the row",
            NAMED,
            &format!("s.items.map(r => <li>{{r.n > 2 ? {USE} : -1}}</li>)"),
            &["-1", "-1", "-1", "30", "0", "10"],
        ),
        case(
            "a list that each row makes",
            NAMED,
            "s.items.map(r => {
                const found = named.filter(m => m.id === r.group);
                return <li>{found.find(m => m.amount >= 0)?.amount ?? 0}</li>;
            })",
            JOINED,
        ),
        Case {
            name: "a list in another list",
            body: NAMED.into(),
            ui: format!("{{s.groups.map(g => <ul>{{s.items.map(r => <li>{{{USE}}}</li>)}}</ul>)}}"),
            view: "/list/1",
            shown: JOINED,
        },
        Case {
            name: "a list under a condition",
            body: NAMED.into(),
            ui: format!("{{s.open ? <ul>{{s.items.map(r => <li>{{{USE}}}</li>)}}</ul> : null}}"),
            view: "/list/0",
            shown: JOINED,
        },
    ]
}

fn shown(row: &Datum) -> String {
    let Value::Record(fields) = &*row.value else {
        panic!("{row:?}")
    };
    let (_, first) = fields.iter().next().unwrap();
    match unwrap_present((*first.value).clone()) {
        Value::Number(value) => f64::from_bits(value.bits()).to_string(),
        value => panic!("{value:?}"),
    }
}

#[test]
fn a_row_costs_the_same_however_much_work_its_shared_value_took() {
    for case in cases() {
        let per_rows = |parts| {
            let fuel = |items| {
                let mut list = board(&case.body, &case.ui, case.view);
                list.fill(items, parts);
                list.fuel()
            };
            // The first eight items include every row a filter keeps.
            fuel(24) - fuel(8)
        };
        assert_eq!(per_rows(40), per_rows(10), "{}", case.name);
    }
}

#[test]
fn shared_values_and_their_labels_match_a_calculation_per_row() {
    for case in cases() {
        for items in [0, 6] {
            let mut list = board(&case.body, &case.ui, case.view);
            list.fill(items, 5);
            let private = list.label_parts("alice");
            let public = list.app.labels.public();
            println!("{}: {items}", case.name);
            list.assert_matches_reference();
            let mut counts = EvalCounters::default();
            let output = list.app.query_output(list.query, &mut counts);
            let rows = output.rows.iter().map(|row| shown(&row.record));
            if items == 0 {
                // No row reads the shared value.
                assert_eq!(rows.len(), 0);
                assert_eq!(output.existence, public);
                continue;
            }
            assert_eq!(rows.collect::<Vec<_>>(), case.shown);
            // A row whose condition takes the other arm does not use the value.
            for row in &output.rows {
                let label = if shown(&row.record) == "-1" {
                    &public
                } else {
                    &private
                };
                assert_eq!(row.record.label, *label, "{}", case.name);
            }
        }
    }
}

#[test]
fn a_shared_value_that_throws_fails_the_list_only_if_it_has_rows() {
    let body = format!("{NAMED} const lost = need(s.parts, 99);");
    // The rows use another shared value, or none.
    for shown in [USE, "r.n"] {
        let rows = format!("<ul>{{s.items.map(r => <li>{{{shown}}}</li>)}}</ul>");
        for (items, fails) in [(0, false), (1, true), (6, true)] {
            let mut list = board(&body, &rows, "/list/0");
            list.fill(items, 5);
            let result =
                list.app
                    .query_with_budget(list.query, &mut EvalCounters::default(), 1_000_000);
            assert_eq!(result.is_err(), fails, "{shown} {items}");
            assert_eq!(list.reference().result.is_err(), fails, "{shown} {items}");
        }
    }
}

#[test]
fn a_value_that_no_row_reaches_cannot_fail_the_list() {
    let rows = format!("s.items.map(r => ({{ value: r.n > 100 ? need(s.parts, 99) : {USE} }}))");
    let body = format!("{NAMED} const lines = {rows};");
    let mut list = board(
        &body,
        "<ul>{lines.map(r => <li>{r.value}</li>)}</ul>",
        "/list/0",
    );
    list.fill(6, 5);
    list.assert_matches_reference();
    let rows = list.rows();
    let rows = rows.iter().map(shown).collect::<Vec<_>>();
    assert_eq!(rows, ["0", "10", "20", "30", "0", "10"]);
}

#[test]
fn a_row_cannot_see_what_another_row_wrote() {
    let body = "const lines = s.items.map(r => {
        const all = s.parts.map(p => p.amount);
        const length = r.n > 2 ? add(all, r.n) : 0;
        return { value: 100 * length + all.length };
    });";
    let mut list = board(
        body,
        "<ul>{lines.map(r => <li>{r.value}</li>)}</ul>",
        "/list/0",
    );
    list.fill(5, 2);
    list.assert_matches_reference();
    let rows = list.rows();
    let rows = rows.iter().map(shown).collect::<Vec<_>>();
    assert_eq!(rows, ["2", "2", "2", "303", "303"]);
}

#[test]
fn a_conditional_find_compares_each_item_with_a_shared_value() {
    let per_items = |sizes: u8| {
        let fuel = |parts| {
            let app = Survey::source(&format!(
                "{HEAD}
                export const Board = pattern((s: PatternState<State>) => {{
                    const last = s.config.sizes.filter(n => n < 3).length;
                    const found = last === 99 ? undefined : s.parts.find(p => p.id === last);
                    return {{ amount: found?.amount ?? 0 }};
                }});"
            ));
            let find = |node: &QueryNode| {
                matches!(&node.operator, Operator::Project { arguments, first: true, .. }
                    if QueryArgument::shared_function(arguments).is_some())
            };
            let mut queries = app.plan.queries.iter();
            let (&query, _) = queries.find(|(_, q)| q.nodes.iter().any(find)).unwrap();
            let mut list = List { app, query };
            list.fill(0, parts);
            let sizes = (0..sizes).map(|n| list.app.value(number(f64::from(n))));
            let sizes = Value::Array(sizes.collect());
            let config = list.app.record(vec![sizes]);
            list.app.set_input("config", config);
            let [amount] = &list.rows()[..] else {
                panic!("one output")
            };
            assert_eq!(shown(amount), "30");
            list.fuel()
        };
        fuel(24) - fuel(8)
    };
    assert_eq!(per_items(40), per_items(10));
}

/// Counts the items of each group in a value that the rows share.
fn counts_per_group(items: u32, body: &str, count: &str) -> Vec<String> {
    let ui = format!("<ul>{{s.groups.map(g => <li>{{{count}}}</li>)}}</ul>");
    let mut list = board(body, &ui, "/list/0");
    assert!(parameters(&list).is_some());
    list.fill(0, 0);
    let app = &mut list.app;
    let relation = app.relation("items");
    let fields = [app.field(relation, "n"), app.field(relation, "group")];
    for i in 0..items {
        let mut id = [1; 32];
        id[..4].copy_from_slice(&u32::to_be_bytes(i));
        let key = RowKey {
            relation,
            id: Id::from_bytes(id),
        };
        let row = Row {
            existence: app.labels.public(),
            fields: fields
                .into_iter()
                .zip([f64::from(i % 4), 0.].map(|n| app.value(number(n))))
                .collect(),
        };
        app.world.partitions.insert(key.clone(), vec![1]);
        app.world.rows.insert(key, row);
    }
    let mut counts = EvalCounters::default();
    let output = app.query_with_budget(list.query, &mut counts, 50_000_000);
    let limit = counts.limit;
    let rows = output.unwrap_or_else(|e| panic!("{e:?}: {limit:?}")).rows;
    rows.iter().map(|row| shown(&row.record)).collect()
}

#[test]
fn rows_can_share_more_references_than_an_array_value_holds() {
    let open = "const open = s.items.filter(r => r.group === 0);";
    let rows = "open.filter(r => r.n === g.n).length";
    assert_eq!(counts_per_group(4100, open, rows), ["1025"; 4]);
    // No record can hold such a list, so it stays an argument of its own.
    let sizes = (0..70).map(|k| format!("const v{k} = s.parts.filter(p => p.id > {k}).length;"));
    let body = format!("{open} {}", sizes.collect::<String>());
    let sizes = (0..70).map(|k| format!("v{k}")).collect::<Vec<_>>();
    let rows = format!("{rows} + g.n * ({})", sizes.join(" + "));
    assert_eq!(counts_per_group(4100, &body, &rows), ["1025"; 4]);
}

#[test]
fn rows_can_share_a_value_larger_than_a_function_may_receive() {
    let fields = (0..20).map(|i| format!("f{i}: r.n")).collect::<Vec<_>>();
    let body = format!(
        "const open = s.items.map(r => ({{ n: r.n, {} }}));",
        fields.join(", ")
    );
    let rows = "open.filter(r => r.n === g.n).length";
    assert_eq!(counts_per_group(4000, &body, rows), ["1000"; 4]);
}

#[test]
fn a_step_that_can_throw_keeps_the_authors_of_the_rows_after_it() {
    for check in ["if (all > 1000) throw new Error('large');", ""] {
        let ui = format!(
            "<ul>{{s.items.map(r => {{
                const all = total(s.parts);
                {check}
                return <li>{{all}} {{r.n}}</li>;
            }})}}</ul>"
        );
        let mut list = board("", &ui, "/list/0");
        list.fill(2, 5);
        let author = IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        };
        let label = Label {
            integrity: vec![author],
            ..Default::default()
        };
        let label = list.app.labels.intern(label).unwrap();
        let relation = list.app.relation("items");
        for (key, row) in list.app.world.rows.iter_mut() {
            if key.relation == relation {
                for field in row.fields.values_mut() {
                    field.label = label.clone();
                }
            }
        }
        list.assert_matches_reference();
        for row in list.rows() {
            let Value::Record(fields) = &*row.value else {
                panic!("{row:?}")
            };
            let authored = fields.iter().any(|(_, value)| {
                let label = list.app.labels.resolve(&value.label).unwrap();
                !label.integrity().is_empty()
            });
            assert!(authored, "{check}");
        }
    }
}

/// Every number that a row shows, in order.
fn cells(row: &Datum) -> Vec<String> {
    let Value::Record(fields) = &*row.value else {
        panic!("{row:?}")
    };
    let text = |field: &Datum| match unwrap_present((*field.value).clone()) {
        Value::Number(value) => f64::from_bits(value.bits()).to_string(),
        value => panic!("{value:?}"),
    };
    fields.values().map(text).collect()
}

/// Shows `body` once for each number `k` below `count`, through a fixed list.
fn each(count: usize, body: &str) -> String {
    let numbers = (0..count).map(|k| k.to_string()).collect::<Vec<_>>();
    format!("{{[{}].map(k => {body})}}", numbers.join(", "))
}

/// The parameters of the function that makes the rows, and how many of them
/// are values that the rows share. `None` if the rows share nothing.
fn parameters(list: &List) -> Option<(usize, usize)> {
    let plan = &list.app.plan;
    plan.queries[&list.query].nodes.iter().find_map(|node| {
        let Operator::Project {
            function,
            arguments,
            ..
        } = &node.operator
        else {
            return None;
        };
        let (_, shared) = QueryArgument::split_shared(arguments);
        let function = &plan.functions[function.0 as usize];
        (!shared.is_empty()).then_some((function.body.parameters.len(), shared.len()))
    })
}

const AMOUNTS: &str = "const amounts = s.parts.map(p => p.amount);";

#[test]
fn a_row_can_use_any_number_of_shared_values() {
    // A function has at most 64 parameters. Two are the parts and the row.
    for count in [62, 63, 200] {
        let shown = each(count, "<i>{above(amounts, 10 * k) + r.n}</i>");
        let ui = format!("<ul>{{s.items.map(r => <li>{shown}</li>)}}</ul>");
        let per_rows = [1, 30].map(|parts| {
            let filled = |items| {
                let mut list = board(AMOUNTS, &ui, "/list/0");
                assert_eq!(parameters(&list), Some((64, 62)), "{count}");
                list.fill(items, parts);
                list
            };
            let mut list = filled(8);
            list.assert_matches_reference();
            for (n, row) in list.rows().iter().enumerate() {
                let above = |k| (usize::from(parts) - 1).saturating_sub(k);
                let expected = (0..count).map(|k| (above(k) + n).to_string());
                assert_eq!(cells(row), expected.collect::<Vec<_>>(), "{count} {parts}");
            }
            filled(24).fuel() - list.fuel()
        });
        assert_eq!(per_rows[0], per_rows[1], "{count}");
    }
}

#[test]
fn every_kind_of_shared_value_reaches_a_row_beside_many_others() {
    // Each entry of a fixed list is `k` here, and `n` counts the rows.
    type Expected = fn(i64, i64) -> i64;
    let cases: [(&str, &str, Expected); 3] = [
        (
            "rows that a condition reads",
            "const part = s.parts.find(p => p.id === k);
            return <i>{r.n > 0 ? part?.amount ?? 0 : -1}</i>;",
            |n, k| match (n, k) {
                (0, _) => -1,
                (_, 5..) => 0,
                _ => 10 * k,
            },
        ),
        (
            "lists",
            "const ids = s.parts.map(p => p.id + k);
            return <i>{above(ids, r.n)}</i>;",
            |n, k| (4 - n + k).min(5),
        ),
        (
            "variables",
            "let sum = total(s.parts) + k;
            return <i>{sum + r.n}</i>;",
            |n, k| 100 + k + n,
        ),
    ];
    for (name, body, expected) in cases {
        let shown = each(63, &format!("{{ {body} }}"));
        let ui = format!("<ul>{{s.items.map(r => <li>{shown}</li>)}}</ul>");
        let mut list = board("", &ui, "/list/0");
        assert_eq!(parameters(&list), Some((64, 62)), "{name}");
        list.fill(3, 5);
        list.assert_matches_reference();
        for (n, row) in (0..).zip(&list.rows()) {
            let expected = (0..63).map(|k| expected(n, k).to_string());
            assert_eq!(cells(row), expected.collect::<Vec<_>>(), "{name}");
        }
    }
}

#[test]
fn a_private_value_stays_private_beside_many_others() {
    let shown = each(63, "<i>{s.parts.find(p => p.id === k)?.amount ?? 0}</i>");
    let ui = format!("<ul>{{s.items.map(r => <li>{shown}</li>)}}</ul>");
    let mut list = board("", &ui, "/list/0");
    assert_eq!(parameters(&list), Some((64, 62)));
    list.fill(2, 63);
    let public = list.app.labels.public();
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        integrity: vec![],
    };
    let private = list.app.labels.intern(private).unwrap();
    let parts = list.app.relation("parts");
    let amount = list.app.field(parts, "amount");
    // Only the last value is private. The first stored part has its amount.
    let mut rows = list.app.world.rows.iter_mut();
    let (_, row) = rows.find(|(key, _)| key.relation == parts).unwrap();
    row.fields.get_mut(&amount).unwrap().label = private.clone();
    list.assert_matches_reference();
    for row in list.rows() {
        let Value::Record(fields) = &*row.value else {
            panic!("{row:?}")
        };
        // The rows receive the last two values in one record, which has the
        // label of everything that was read for it.
        let labels = fields.values().map(|field| &field.label);
        let expected = (0..63).map(|k| if k < 61 { &public } else { &private });
        assert!(labels.eq(expected), "{fields:?}");
    }
}
