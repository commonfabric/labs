//! Rows, counts and labels of a list, alone and beside a value that it does not use.

use super::{Survey, number, text};
use commonfabric_core_exec::{
    Datum, Refusal, RowKey, Value,
    eval::{EvalCounters, QueryOutput},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, FactoredLabel, Label, TimedLabel};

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
                let fields = fields.iter().flat_map(|(_, field)| self.resolved(field));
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

#[test]
fn a_query_has_the_same_rows_and_labels_beside_a_value_that_it_does_not_use() {
    for list in [
        "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
        "s.items.filter(i=>i.at>1).length",
        "s.items.some(i=>i.at>2)",
        "s.items.every(i=>i.at>2)",
        "s.items.toSorted((a,b)=>b.at-a.at).slice(1).length",
        "s.items.map((i,n)=>`${n} ${i.text}`)",
        "s.items.filter(i=>{const at=i.at;return at>1;}).map(i=>i.text)",
    ] {
        let read = |statement: &str| {
            let mut app = board(statement, list);
            let private = Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                integrity: vec![],
            };
            let private = app.labels.intern(private).unwrap();
            app.item(1, "one", 1., "a");
            app.labeled_item(2, "two", 2., "a", private);
            app.item(3, "three", 3., "b");
            let output = app.query_output(app.list(), &mut EvalCounters::default());
            let rows = output.rows.iter();
            let rows = rows.map(|row| (row.id, app.resolved(&row.record)));
            let existence = app.labels.resolve(&output.existence).unwrap().clone();
            (existence, rows.collect::<Vec<_>>())
        };
        let alone = read("");
        let mut labels = alone.1.iter().flat_map(|(_, parts)| parts).map(|(_, l)| l);
        assert!(labels.any(|l| !l.confidentiality().is_empty()), "{list}");
        assert_eq!(read("const other=s.tags.length;"), alone, "{list}");
    }
}

#[test]
fn a_list_reads_more_rows_than_one_array_holds() {
    const ROWS: u32 = 5_000;
    let all = ROWS as usize;
    let equal = "s.items.filter(i=>i.group===s.current).map(i=>i.text)";
    let one = [
        ("s.items.filter(i=>i.at>0).length", number(5_000.)),
        ("s.items.filter(({at})=>at>0).length", number(5_000.)),
        (
            "s.items.toSorted((a,b)=>b.at-a.at).slice(3).length",
            number(4_997.),
        ),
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
            [lists[1..].to_vec(), one.to_vec()].concat(),
        ),
    ] {
        for (list, rows, last) in lists {
            let mut app = board(statement, list);
            let first = app.item(1, "one", 1., "a");
            let other = app.world.rows[&first].clone();
            for n in 1..ROWS {
                let mut id = [2; 32];
                id[..4].copy_from_slice(&n.to_le_bytes());
                let id = Id::from_bytes(id);
                app.world.rows.insert(RowKey { id, ..first }, other.clone());
            }
            let mut counts = EvalCounters::default();
            let output = app.query_with_budget(app.list(), &mut counts, 100_000_000);
            let limit = counts.limit;
            let output = output.unwrap_or_else(|e| panic!("{statement} {list} {e:?} {limit:?}"));
            assert_eq!(output.rows.len(), rows, "{statement} {list}");
            let (value, _) = app.resolved(&output.rows[rows - 1].record).pop().unwrap();
            assert_eq!(value, Some(last), "{statement} {list}");
        }
    }
}

#[test]
fn a_value_that_throws_still_fails_the_list_beside_it() {
    let mut app = board("const other=positive(s.limit);", "s.items.map(i=>i.text)");
    app.item(1, "one", 1., "a");
    assert_eq!(
        app.output("list"),
        Value::Array(vec![app.value(text("one"))])
    );
    app.set_input("limit", number(-1.));
    let refused = app.query_with_budget(app.list(), &mut EvalCounters::default(), 1_000_000);
    assert!(matches!(refused, Err(Refusal::Refused)));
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
    let Value::Record(fields) = only_value(&output) else {
        panic!("{:?}", output.rows)
    };
    let values = fields.values().map(|field| (*field.value).clone());
    let expected = [number(1.), Value::Array(vec![title])];
    assert_eq!(values.collect::<Vec<_>>(), expected);
}

/// The memory limit of a query must not depend on fields that a count leaves out.
#[test]
fn a_count_reads_more_wide_rows_than_one_array_holds() {
    const ROWS: u32 = 5_000;
    let columns = (0..20).map(|n| format!("c{n:02}:number;"));
    let columns = columns.collect::<String>();
    for statement in ["", "const other=s.tags.length;"] {
        let mut app = Survey::source(&format!(
            r#"
            import {{pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
            interface State {{ items:{{{columns}}}[]; tags:Default<{{title:string}}[],[]>; }}
            export const Board=pattern((s:PatternState<State>)=>{{
              {statement}
              return {{list:s.items.filter(i=>i.c00>0).length}};
            }});"#
        ));
        let names = (0..20).map(|n| format!("c{n:02}"));
        let names = names.collect::<Vec<_>>();
        let one = app.value(number(1.));
        let fields = names.iter().map(|name| (name.as_str(), one.clone()));
        let first = app.supply("items", 1, &fields.collect::<Vec<_>>());
        let other = app.world.rows[&first].clone();
        for n in 1..ROWS {
            let mut id = [2; 32];
            id[..4].copy_from_slice(&n.to_le_bytes());
            let id = Id::from_bytes(id);
            app.world.rows.insert(RowKey { id, ..first }, other.clone());
        }
        let mut counts = EvalCounters::default();
        let output = app.query_with_budget(app.list(), &mut counts, 100_000_000);
        let limit = counts.limit;
        let output = output.unwrap_or_else(|e| panic!("{statement} {e:?} {limit:?}"));
        assert_eq!(*only_value(&output), number(ROWS.into()));
    }
}
