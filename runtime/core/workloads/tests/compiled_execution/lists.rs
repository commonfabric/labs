//! A list reads and labels its rows the same beside a value that it does not use.

use super::{Survey, number, text};
use commonfabric_core_exec::{Datum, Refusal, RowKey, Value, eval::EvalCounters};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, Label};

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
    fn item(&mut self, id: u8, name: Datum, at: f64, group: &str) -> RowKey {
        let fields = [
            ("text", name),
            ("at", self.value(number(at))),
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
}

#[test]
fn a_list_has_the_same_rows_and_labels_beside_a_value_that_it_does_not_use() {
    for list in [
        "s.items.map(i=>i.text)",
        "s.items.map(i=>({text:i.text,here:i.group===s.current}))",
        "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
        "s.items.filter(i=>i.at>1).length",
        "s.items.some(i=>i.at>2)",
        "s.items.toSorted((a,b)=>b.at-a.at).slice(0,s.limit).map(i=>i.text)",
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
            let name = app.value(text("one"));
            app.item(1, name, 1., "a");
            app.item(2, Datum::new(text("two"), private), 2., "b");
            let name = app.value(text("three"));
            app.item(3, name, 3., "a");
            let output = app.query_output(app.list(), &mut EvalCounters::default());
            let rows = output.rows.into_iter().map(|row| (row.id, row.record));
            (output.existence, rows.collect::<Vec<_>>())
        };
        let alone = read("");
        assert!(!alone.1.is_empty(), "{list}");
        assert_eq!(read("const other=s.tags.length;"), alone, "{list}");
    }
}

#[test]
fn a_filtered_list_beside_a_value_reads_more_rows_than_one_array_holds() {
    let mut app = board(
        "const other=s.tags.length;",
        "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
    );
    let name = app.value(text("one"));
    let first = app.item(1, name, 1., "a");
    let group = app.field(first.relation, "group");
    let mut other = app.world.rows[&first].clone();
    other.fields.insert(group, app.value(text("b")));
    for n in 0..5_000u32 {
        let mut id = [2; 32];
        id[..4].copy_from_slice(&n.to_le_bytes());
        let id = Id::from_bytes(id);
        app.world.rows.insert(RowKey { id, ..first }, other.clone());
    }
    assert_eq!(app.outputs("list"), [text("one")]);
}

#[test]
fn a_value_that_throws_still_fails_the_list_beside_it() {
    let mut app = board("const other=positive(s.limit);", "s.items.map(i=>i.text)");
    let name = app.value(text("one"));
    app.item(1, name, 1., "a");
    assert_eq!(
        app.output("list"),
        Value::Array(vec![app.value(text("one"))])
    );
    app.set_input("limit", number(-1.));
    let refused = app.query_with_budget(app.list(), &mut EvalCounters::default(), 1_000_000);
    assert!(matches!(refused, Err(Refusal::Refused)));
}
