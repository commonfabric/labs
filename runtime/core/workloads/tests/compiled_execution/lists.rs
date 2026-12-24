//! Rows, counts and labels of a list, alone and beside a value that it does not use.

use super::{Survey, number, shared_rows::List, text};
use commonfabric_core_exec::{
    Datum, Refusal, RowKey, Value,
    eval::{EvalCounters, QueryOutput},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, FactoredLabel, IntegrityAtom, Label, TimedLabel};

fn board(statement: &str, list: &str) -> Survey {
    Survey::source(&format!(
        r#"
        import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
        type Item={{text:string;at:number;group:string}};
        interface State {{
          items:Item[];
          tags:Default<{{title:string}}[],[]>;
          current:Default<string,"a">;
          limit:Default<number,2>;
        }}
        function positive(n:number):number{{if(n<0)throw new Error("negative");return n;}}
        export const Board=pattern((s:PatternState<State>)=>{{
          {statement}
          return {{list:{list}}};
        }});"#
    ))
}

impl Survey {
    fn item(&mut self, id: u8, name: &str, at: f64, group: &str) -> RowKey {
        let public = self.labels.public();
        self.labeled_item(id, name, at, group, public)
    }

    /// Adds an item whose text and number carry `label`.
    fn labeled_item(
        &mut self,
        id: u8,
        name: &str,
        at: f64,
        group: &str,
        label: TimedLabel,
    ) -> RowKey {
        let fields = [
            ("text", Datum::new(text(name), label.clone())),
            ("at", Datum::new(number(at), label)),
            ("group", self.value(text(group))),
        ];
        self.supply("items", id, &fields)
    }

    /// Copies the row `first` until its collection has `rows` rows.
    fn repeat(&mut self, first: &RowKey, rows: u32) {
        let row = self.world.rows[first].clone();
        for n in 1..rows {
            let mut id = [2; 32];
            id[..4].copy_from_slice(&n.to_le_bytes());
            let id = Id::from_bytes(id);
            self.world.rows.insert(RowKey { id, ..*first }, row.clone());
        }
    }

    fn list(&self) -> QueryId {
        let outputs = &self.plan.interface.outputs;
        let (view, _) = outputs
            .iter()
            .find(|(_, output)| output.name.current == Text::from("list"))
            .unwrap();
        self.plan.views[view].query
    }

    /// A scalar, or a record or array and its parts, each with its resolved label.
    /// The ID of a label is specific to the dictionary of one survey.
    fn resolved(&self, datum: &Datum) -> Vec<(Option<Value>, FactoredLabel)> {
        let label = self.labels.resolve(&datum.label).unwrap().clone();
        match &*datum.value {
            Value::Record(fields) => {
                let fields = fields.values().flat_map(|field| self.resolved(field));
                [(None, label)].into_iter().chain(fields).collect()
            }
            Value::Array(items) => {
                let items = items.iter().flat_map(|item| self.resolved(item));
                [(None, label)].into_iter().chain(items).collect()
            }
            Value::Text(_) | Value::Number(_) | Value::Int(_) | Value::Bool(_) => {
                vec![(Some((*datum.value).clone()), label)]
            }
            value => panic!("{value:?}"),
        }
    }
}

const COUNTS: [&str; 4] = [
    "s.items.filter(i=>i.at>1).length",
    "s.items.some(i=>i.at>2)",
    "s.items.every(i=>i.at>2)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(1).length",
];

#[test]
fn a_query_has_the_same_rows_and_labels_beside_a_value_that_it_does_not_use() {
    // Whether a text that the list shows is still the one that its author wrote.
    let lists = [
        (
            "s.items.filter(i=>i.group===s.current).map(i=>({text:i.text}))",
            true,
        ),
        ("s.items.map((i,n)=>`${n} ${i.text}`)", false),
        (
            "s.items.filter(i=>{const at=i.at;return at>1;}).map(i=>({text:i.text}))",
            true,
        ),
    ];
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        integrity: vec![],
    };
    let signed = Label {
        confidentiality: vec![],
        integrity: vec![IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        }],
    };
    // An ordered count is a function beside such a value.
    let counts = COUNTS[..3].iter().map(|&count| (count, false));
    for (list, passes) in lists.into_iter().chain(counts) {
        // One item of three carries the label.
        let read = |statement: &str, label: &Label| {
            let mut app = board(statement, list);
            let label = app.labels.intern(label.clone()).unwrap();
            app.item(1, "one", 1., "a");
            app.labeled_item(2, "two", 2., "a", label);
            app.item(3, "three", 3., "b");
            let output = app.query_output(app.list(), &mut EvalCounters::default());
            let rows = output.rows.iter();
            let rows = rows.map(|row| (row.id, app.resolved(&row.record)));
            let existence = app.labels.resolve(&output.existence).unwrap().clone();
            (existence, rows.collect::<Vec<_>>())
        };
        for label in [&private, &signed] {
            let alone = read("", label);
            let parts = alone.1.iter().flat_map(|(_, parts)| parts);
            let labels = Vec::from_iter(parts.map(|(_, label)| label));
            if label == &private {
                assert!(
                    labels.iter().any(|l| !l.confidentiality().is_empty()),
                    "{list}"
                );
            } else {
                // A computed value, such as a count, has no author.
                let kept = labels.iter().any(|l| !l.integrity().is_empty());
                assert_eq!(kept, passes, "{list}");
            }
            assert_eq!(read("const other=s.tags.length;", label), alone, "{list}");
        }
    }
}

#[test]
fn a_list_reads_more_rows_than_one_array_holds() {
    const ROWS: u32 = 5_000;
    let all = ROWS as usize;
    let equal = "s.items.filter(i=>i.group===s.current).map(i=>i.text)";
    let one = [
        (
            "s.items.toSorted((a,b)=>b.at-a.at).slice(3).length",
            number(4_997.),
        ),
        ("s.items.filter(i=>i.at>0).length", number(5_000.)),
        ("s.items.filter(({at})=>at>0).length", number(5_000.)),
        ("s.items.some(i=>i.at>0)", Value::Bool(true)),
        ("s.items.every(i=>i.at<0)", Value::Bool(false)),
    ];
    let one = one.map(|(list, value)| (list, 1, value));
    let lists = [
        ("s.items.map(i=>i.text)", all, text("one")),
        (equal, all, text("one")),
    ];
    for (statement, lists) in [
        ("", [lists.to_vec(), one.to_vec()].concat()),
        (
            "const other=s.tags.length;",
            [lists[1..].to_vec(), one[1..].to_vec()].concat(),
        ),
    ] {
        for (list, rows, last) in lists {
            let mut app = board(statement, list);
            let first = app.item(1, "one", 1., "a");
            app.repeat(&first, ROWS);
            let mut counts = EvalCounters::default();
            let output = app.query_with_budget(app.list(), &mut counts, 100_000_000);
            let limit = counts.limit;
            let output = output.unwrap_or_else(|e| panic!("{statement} {list} {e:?} {limit:?}"));
            assert_eq!(output.rows.len(), rows, "{statement} {list}");
            let (value, _) = app.resolved(&output.rows[rows - 1].record).pop().unwrap();
            assert_eq!(value, Some(last), "{statement} {list}");
            if rows == 1 {
                let query = app.list();
                List { app, query }.assert_matches_reference();
            }
        }
    }
}

#[test]
fn a_value_that_throws_still_fails_the_list_beside_it() {
    for list in ["s.items.map(i=>i.text)", "s.items.filter(i=>i.at>0).length"] {
        let mut app = board("const other=positive(s.limit);", list);
        app.item(1, "one", 1., "a");
        let output = app.query_output(app.list(), &mut EvalCounters::default());
        let value = only_value(&output);
        let expected = match value {
            Value::Array(items) => items.len() == 1,
            value => *value == number(1.),
        };
        assert!(expected, "{list} {value:?}");
        app.set_input("limit", number(-1.));
        let refused = app.query_with_budget(app.list(), &mut EvalCounters::default(), 1_000_000);
        assert!(matches!(refused, Err(Refusal::Refused)), "{list}");
    }
}

/// The value of an output with one row and one column.
fn only_value(output: &QueryOutput) -> &Value {
    let [row] = output.rows.as_slice() else {
        panic!("{} rows", output.rows.len())
    };
    let Value::Record(columns) = &*row.record.value else {
        panic!("{:?}", row.record)
    };
    let [column] = Vec::from_iter(columns.values())[..] else {
        panic!("{} columns", columns.len())
    };
    &column.value
}

#[test]
fn a_row_reads_the_length_and_the_elements_of_another_list() {
    let mut app = board(
        "",
        "s.items.map(_=>({count:s.tags.length,titles:s.tags.map(t=>t.title)}))",
    );
    app.item(1, "one", 1., "a");
    let title = app.value(text("violet"));
    app.supply("tags", 2, &[("title", title.clone())]);
    let output = app.query_output(app.list(), &mut EvalCounters::default());
    let value = only_value(&output);
    let Value::Record(fields) = value else {
        panic!("{value:?}")
    };
    let values = fields.values().map(|field| (*field.value).clone());
    let expected = [number(1.), Value::Array(vec![title])];
    assert_eq!(values.collect::<Vec<_>>(), expected);
}

/// The memory limit of a query must not depend on fields that a count leaves out.
#[test]
fn a_count_reads_more_rows_than_the_memory_limit_holds_whole() {
    for (columns, rows) in [(3, 20_000), (20, 5_000)] {
        let names = (0..columns).map(|n| format!("c{n:02}"));
        let names = names.collect::<Vec<_>>();
        let fields = names.iter().map(|name| format!("{name}:number;"));
        let fields = fields.collect::<String>();
        for statement in ["", "const other=s.tags.length;"] {
            let mut app = Survey::source(&format!(
                r#"
                import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
                interface State {{ items:{{{fields}}}[]; tags:Default<{{title:string}}[],[]>; }}
                export const Board=pattern((s:PatternState<State>)=>{{
                  {statement}
                  return {{list:s.items.filter(i=>i.c00>0).length}};
                }});"#
            ));
            let one = app.value(number(1.));
            let values = names.iter().map(|name| (name.as_str(), one.clone()));
            let first = app.supply("items", 1, &values.collect::<Vec<_>>());
            app.repeat(&first, rows);
            let mut counts = EvalCounters::default();
            let output = app.query_with_budget(app.list(), &mut counts, 100_000_000);
            let limit = counts.limit;
            let output = output.unwrap_or_else(|e| panic!("{columns} {statement} {e:?} {limit:?}"));
            assert_eq!(*only_value(&output), number(rows.into()));
        }
    }
}

/// The interpreter that keeps every element gives the same number and label.
#[test]
fn a_count_has_the_label_of_the_rows_and_fields_that_decide_it() {
    for list in COUNTS {
        for (private, observed) in [("at", true), ("text", false), ("existence", true)] {
            let mut app = board("", list);
            for (id, at) in [(1, 1.), (2, 2.), (3, 3.)] {
                app.item(id, "item", at, "a");
            }
            let label = Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                integrity: vec![],
            };
            let label = app.labels.intern(label).unwrap();
            let relation = app.relation("items");
            let field = (private != "existence").then(|| app.field(relation, private));
            for (key, row) in app.world.rows.iter_mut() {
                if key.id == Id::from_bytes([2; 32]) {
                    match field {
                        Some(field) => row.fields.get_mut(&field).unwrap().label = label.clone(),
                        None => row.existence = label.clone(),
                    }
                }
            }
            let query = app.list();
            let mut count = List { app, query };
            count.assert_matches_reference();
            let rows = count.rows();
            let parts = count.app.resolved(&rows[0]);
            let labeled = parts.iter().any(|(_, l)| !l.confidentiality().is_empty());
            assert_eq!(labeled, observed, "{private} {list}");
        }
    }
}
