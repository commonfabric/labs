//! The part of a list callback that does not depend on the row runs once.

use super::*;
use commonfabric_core_reference::plan_exec as reference;
use std::collections::BTreeMap;

const HEAD: &str = r#"
    import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
    interface Part { id: number; amount: number }
    interface Mark { id: number; part: number }
    interface Item { n: number; group: number }
    function need(parts: readonly Part[], id: number): number {
        const found = parts.find(p => p.id === id);
        if (!found) throw new Error("missing");
        return found.amount;
    }
    type State = {
        items: Item[]; marks: Mark[]; parts: Part[]; groups: Item[]; open: boolean;
        config: { sizes: number[] };
    };
"#;

/// Each mark looks for its part, so this value costs marks times parts.
const NAMED: &str = "const named = s.marks.map(m => ({
    id: m.id, amount: s.parts.find(p => p.id === m.part)?.amount ?? 0,
}));";

const USE: &str = "named.filter(m => m.id === r.group).map(m => m.amount).join()";

struct List {
    app: Survey,
    query: QueryId,
}

fn board(body: &str, ui: &str, view: &str) -> List {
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

    fn fuel(&mut self) -> u64 {
        let mut counts = EvalCounters::default();
        self.app.query_output(self.query, &mut counts);
        counts.fuel_used
    }

    fn rows(&mut self) -> Vec<Datum> {
        self.app.query(self.query)
    }

    /// Runs the same query in the interpreter that repeats all work per row.
    fn reference(&mut self) -> reference::Run {
        let world = reference_world(&self.app);
        let clearance = Clearance::new(
            &make_principal(0, &[Atom::User("alice".into())]),
            &[],
            MemoPosition::default(),
        );
        let environment = reference::Environment {
            origin: Default::default(),
            world: &world,
            clearance: &clearance,
            reader: None,
            library: &BTreeMap::new(),
            identity: &SpaceIdentity::new(&[8; 32]),
            ingress: 0,
        };
        let labels = &mut self.app.labels;
        let plan = &self.app.plan;
        reference::interpret_query(plan, self.query, vec![], &environment, labels, 10_000_000)
            .unwrap()
    }

    /// Compares each row's value and label with the reference interpreter's.
    fn assert_matches_reference(&mut self) {
        let expected = self.reference().result.unwrap();
        let reference::Value::Array(expected) = &*expected.value else {
            panic!("{expected:?}")
        };
        let rows = self.rows();
        assert_eq!(rows.len(), expected.len());
        for (row, expected) in rows.iter().zip(expected) {
            assert_eq!(&reference_value(row), expected);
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
            "let last = 0; for (const p of s.parts) if (p.id === 3) last = p.id;",
            "s.items.filter(r => r.n === last).map(r => <li>{r.n}</li>)",
            &["3"],
        ),
        case(
            "a computed list",
            &format!("{NAMED} const shown = s.items.map(r => ({{ text: {USE} }}));"),
            "shown.map(r => <li>{r.text}</li>)",
            JOINED,
        ),
        case(
            "an assigned variable",
            "let total = 0; for (const p of s.parts) total += p.amount;",
            "s.items.map(r => <li>{total + r.n}</li>)",
            &["100", "101", "102", "103", "104", "105"],
        ),
        case(
            "a map",
            "const byId = new Map<number, number>();
             for (const p of s.parts) byId.set(p.id, p.amount);",
            "s.items.map(r => <li>{byId.get(r.group) ?? 0}</li>)",
            JOINED,
        ),
        case(
            "a condition in the row",
            NAMED,
            &format!("s.items.map(r => <li>{{r.n > 2 ? {USE} : 'none'}}</li>)"),
            &["none", "none", "none", "30", "0", "10"],
        ),
        case(
            "a list each row fills",
            NAMED,
            "s.items.map(r => {
                const found: number[] = [];
                for (const m of named) if (m.id === r.group) found.push(m.amount);
                return <li>{found.join()}</li>;
            })",
            JOINED,
        ),
        Case {
            name: "a list in another list",
            body: NAMED.into(),
            ui: format!("{{s.groups.map(g => <ul>{{s.items.map(r => <li>{{{USE}}}</li>)}}</ul>)}}"),
            shown: JOINED,
        },
        Case {
            name: "a list under a condition",
            body: NAMED.into(),
            ui: format!("{{s.open ? <ul>{{s.items.map(r => <li>{{{USE}}}</li>)}}</ul> : null}}"),
            shown: JOINED,
        },
    ]
}

fn shown(row: &Datum) -> String {
    let Value::Record(fields) = &*row.value else {
        panic!("{row:?}")
    };
    match unwrap_present((*fields[&0].value).clone()) {
        Value::Text(value) => String::from_utf16(&value.to_utf16()).unwrap(),
        Value::Number(value) => f64::from_bits(value.bits()).to_string(),
        value => panic!("{value:?}"),
    }
}

#[test]
fn a_row_costs_the_same_however_much_work_its_shared_value_took() {
    for case in cases() {
        let per_rows = |parts| {
            let fuel = |items| {
                let mut list = board(&case.body, &case.ui, "/list/0");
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
            let mut list = board(&case.body, &case.ui, "/list/0");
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
            assert!(output.rows.iter().all(|row| row.record.label == private));
        }
    }
}

#[test]
fn a_shared_value_that_throws_fails_the_list_only_if_it_has_rows() {
    let body = format!("{NAMED} const lost = need(s.parts, 99);");
    let rows = format!("<ul>{{s.items.map(r => <li>{{{USE}}}</li>)}}</ul>");
    for (items, fails) in [(0, false), (1, true), (6, true)] {
        let mut list = board(&body, &rows, "/list/0");
        list.fill(items, 5);
        let result =
            list.app
                .query_with_budget(list.query, &mut EvalCounters::default(), 1_000_000);
        assert_eq!(result.is_err(), fails, "{items}");
        assert_eq!(list.reference().result.is_err(), fails, "{items}");
    }
}

#[test]
fn a_value_that_no_row_reaches_cannot_fail_the_list() {
    for rows in [
        format!("s.items.map(r => ({{ text: r.n > 100 ? `${{need(s.parts, 99)}}` : {USE} }}))"),
        format!(
            "s.items.map(r => {{
                if (r.n < 100) return {{ text: {USE} }};
                return {{ text: `${{need(s.parts, 99)}}` }};
            }})"
        ),
    ] {
        let body = format!("{NAMED} const lines = {rows};");
        let mut list = board(
            &body,
            "<ul>{lines.map(r => <li>{r.text}</li>)}</ul>",
            "/list/0",
        );
        list.fill(6, 5);
        list.assert_matches_reference();
        let rows = list.rows();
        let rows = rows.iter().map(shown).collect::<Vec<_>>();
        assert_eq!(rows, ["0", "10", "20", "30", "0", "10"]);
    }
}

#[test]
fn a_row_cannot_see_what_another_row_wrote() {
    let body = "const lines = s.items.map(r => {
        const all = s.parts.map(p => p.amount);
        const copy = [...all];
        if (r.n > 2) all.push(r.n);
        copy.push(r.n);
        return { text: `${all.join()} ${copy.length}` };
    });";
    let mut list = board(
        body,
        "<ul>{lines.map(r => <li>{r.text}</li>)}</ul>",
        "/list/0",
    );
    list.fill(5, 2);
    list.assert_matches_reference();
    let rows = list.rows();
    let rows = rows.iter().map(shown).collect::<Vec<_>>();
    assert_eq!(rows, ["0,10 3", "0,10 3", "0,10 3", "0,10,3 3", "0,10,4 3"]);
}

#[test]
fn a_conditional_find_compares_each_item_with_a_shared_value() {
    let per_items = |sizes: u8| {
        let fuel = |items| {
            let mut list = board(
                "let last = 0;
                 for (const n of s.config.sizes) if (n === 3) last = n;
                 const found = last === 99 ? undefined : s.items.find(r => r.n === last);",
                "<p>{found === undefined ? 'none' : `group ${found.group}`}</p>",
                "",
            );
            list.fill(items, 0);
            let sizes = (0..sizes).map(|n| list.app.value(number(f64::from(n))));
            let sizes = Value::Array(sizes.collect());
            let config = list.app.record(vec![sizes]);
            list.app.set_input("config", config);
            list.fuel()
        };
        fuel(24) - fuel(8)
    };
    assert_eq!(per_items(40), per_items(10));
}
