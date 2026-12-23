//! A list has the same query wherever the pattern body leaves it alone.

use super::request;
use commonfabric_core_compiler::{CompileResponse, compile_in_process};
use commonfabric_core_ir::plan::{
    ExecutablePlan, LabelExpr, Operator, Text, decode_hashed_executable,
};

/// Each expression over `s.items`.
const LISTS: [&str; 50] = [
    "s.items.map(i=>i.text)",
    "s.items.map(i=>({text:i.text,at:i.at}))",
    "s.items.map(({text,at})=>({text,at}))",
    "s.items.map(i=>`${i.text} (${i.at})`)",
    "s.items.map(i=>i.done?\"done\":i.text)",
    "s.items.map(i=>i.note??\"none\")",
    "s.items.map(i=>i.labels.length)",
    "s.items.map(i=>shout(i.text))",
    "s.items.map(line)",
    "s.items.map(i=>({text:i.text,tags:s.tags.length}))",
    "s.items.map(i=>({pending:once(send,{text:i.text}).pending}))",
    "s.items.filter(i=>i.done).map(i=>i.text)",
    "s.items.filter(i=>i.done).filter(i=>i.at>2).map(i=>i.text)",
    "s.items.filter(i=>i.done).length",
    "s.items.filter(({done})=>done).length",
    "s.items.filter(i=>i.note!==undefined&&i.note.length>2).length",
    "s.items.filter(i=>i.labels.includes(i.group)).length",
    "s.items.filter(i=>s.tags.some(t=>t.group===i.group)).length",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,3).length",
    "s.items.some(i=>i.done)",
    "s.items.every(i=>i.done)",
    "s.items.toReversed().map(i=>i.text)",
    "s.items.toSorted((a,b)=>b.at-a.at).map(i=>i.text)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,20)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,20).map(i=>i.text)",
    "s.items.slice(0,20).map(i=>i.text)",
    "s.items.slice(-3).map(i=>i.text)",
    // The callback or the bound reads another field.
    "s.items.map(i=>({text:i.text,here:i.group===s.current}))",
    "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
    "s.items.filter(i=>i.at>s.limit).map(i=>i.text)",
    "s.items.filter(i=>i.at>s.limit).length",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,s.limit).map(i=>i.text)",
    "s.tags.map(t=>({title:t.title,items:s.items.filter(i=>i.group===t.group).map(i=>i.text)}))",
    // The query cannot take these bounds as arguments.
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,s.tags.length).map(i=>i.text)",
    "s.items.filter(i=>i.done).slice(0,s.limit*(s.current.length+1)).length",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,members().length).map(i=>i.text)",
    "s.items.toReversed().slice(0,myRole()===\"owner\"?3:1).map(i=>i.text)",
    // The callback reads the viewer or the state of a wish.
    "s.items.filter(()=>myRole()===\"owner\").map(i=>i.text)",
    "s.items.filter(i=>i.done&&myRole()===\"owner\").length",
    "s.items.map(i=>({text:i.text,people:members().length}))",
    "s.items.map(i=>({text:i.text,missing:missing(s.notes)}))",
    "s.items.map(i=>({text:i.text,ready:isReady(s.notes)}))",
    "s.items.map(i=>isUnavailable(s.notes)?\"\":i.text)",
    "s.items.some(i=>i.done&&isReady(s.notes))",
    "s.items.map(()=>1)",
    // A query stage cannot hold these callbacks.
    "s.items.map((i,n)=>`${n} ${i.text}`)",
    "s.items.filter((_,n)=>n>2).map(i=>i.text)",
    "s.items.map(i=>{const text=i.text;return text.trim();})",
    "s.items.filter(i=>{const at=i.at;return at>2;}).length",
    "s.items.toSorted((a,b)=>{const by=b.at-a.at;return by;}).map(i=>i.text)",
];

fn build(statement: &str, list: &str) -> CompileResponse {
    let source = format!(
        r#"
import {{handler,isReady,isUnavailable,members,myRole,once,pattern,type Default,type PatternState,type Wish}} from '@commonfabric/pattern-language';
type Item={{text:string;done:boolean;at:number;group:string;note?:string;labels:string[]}};
type Tag={{group:string;title:string}};
interface State {{
  items:Default<Item[],[]>;
  tags:Default<Tag[],[]>;
  saved:Default<{{copy:string}}[],[]>;
  current:Default<string,"a">;
  limit:Default<number,20>;
  notes?:Wish<{{title:string}}[],"space","notes">;
}}
const missing=(notes?:{{title:string}}[])=>isUnavailable(notes);
const shout=(text:string)=>text.toUpperCase();
const line=(item:Item)=>item.text;
function positive(n:number):number{{if(n<0)throw new Error("negative");return n;}}
const add=handler<{{text:string}},State>(({{text}},s)=>{{
  s.items.push({{text,done:false,at:1,group:"a",labels:[]}});
}});
const save=handler<{{text:string}},State>(({{text}},s)=>{{s.saved.push({{copy:text}});}});
export const Main=pattern((s:PatternState<State>)=>{{
  const send=save(s);
  {statement}
  return {{add:add(s),send,list:{list}}};
}});"#
    );
    compile_in_process(&request(&source))
}

fn plan(statement: &str, list: &str) -> ExecutablePlan {
    let response = build(statement, list);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{statement} {list} {response:?}")
    };
    decode_hashed_executable(&compiled.plan_bytes).unwrap().0
}

/// The operators of the query behind the exported list.
fn operators(plan: &ExecutablePlan) -> Vec<std::mem::Discriminant<Operator>> {
    let (view, _) = plan
        .interface
        .outputs
        .iter()
        .find(|(_, output)| output.name.current == Text::from("list"))
        .unwrap();
    plan.queries[&plan.views[view].query]
        .nodes
        .iter()
        .map(|node| std::mem::discriminant(&node.operator))
        .collect()
}

#[test]
fn a_list_keeps_its_query_beside_a_value_that_it_does_not_use() {
    for list in LISTS {
        let alone = operators(&plan("", list));
        for statement in [
            "const other=20;",
            "const other=s.current.trim();",
            "const other=s.tags.length;",
            "const other=s.tags.map(t=>t.title);",
            "const other=[s.current];",
        ] {
            assert_eq!(
                operators(&plan(statement, list)),
                alone,
                "{statement} {list}"
            );
        }
    }
}

#[test]
fn a_list_beside_a_value_that_can_throw_is_calculated_with_it() {
    let whole = operators(&plan("", "s.items.map((i,n)=>n)"));
    let list = "s.items.map(i=>i.text)";
    assert_ne!(operators(&plan("", list)), whole);
    let beside = plan("const other=positive(s.limit);", list);
    assert_eq!(operators(&beside), whole);
}

#[test]
fn a_list_that_reads_a_whole_collection_says_so_at_the_list() {
    for (list, message) in [
        ("s.items.map(i=>i.text)", "The query scans the collection."),
        (
            "s.items.map(i=>i.text+s.current)",
            "The query scans the collection.",
        ),
        (
            "s.items.filter(i=>i.at>s.limit).map(i=>i.text)",
            "The filter scans the collection.",
        ),
    ] {
        for statement in ["", "const other=s.current.trim();"] {
            let CompileResponse::Analyzed { diagnostics, .. } = build(statement, list) else {
                panic!("{statement} {list}")
            };
            let [notice] = diagnostics.as_slice() else {
                panic!("{statement} {list} {diagnostics:?}")
            };
            assert_eq!(
                (notice.rule.as_str(), notice.message.as_str()),
                ("VIEW-11", message)
            );
        }
    }
    let indexed = "s.items.filter(i=>i.group===s.current).map(i=>i.text)";
    let CompileResponse::Analyzed { diagnostics, .. } = build("", indexed) else {
        panic!("{indexed}")
    };
    assert_eq!(diagnostics, []);
}

#[test]
fn a_comparator_needs_two_parameters() {
    for statement in ["", "const other=s.tags.length;"] {
        let list = "s.items.toSorted((a)=>a.at).map(i=>i.text)";
        let CompileResponse::Rejected(diagnostics) = build(statement, list) else {
            panic!("{statement}")
        };
        assert_eq!(
            diagnostics[0].message,
            "use a comparator with two parameters"
        );
        assert_ne!(diagnostics[0].line, 1);
    }
}

#[test]
fn a_list_takes_a_declared_label_with_and_without_a_value_beside_it() {
    for statement in ["", "const other=s.name.trim();"] {
        let source = format!(
            r#"
import {{pattern,type Confidential,type Default,type PatternState}} from '@commonfabric/pattern-language';
type Private=readonly [{{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}}];
interface State {{items:Default<{{text:string}}[],[]>; name:Default<string,"">}}
export const Main=pattern<State,{{list:Confidential<string[],Private>}}>((s:PatternState<State>)=>{{
  {statement}
  return {{list:s.items.map(i=>i.text)}};
}});"#
        );
        let response = compile_in_process(&request(&source));
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{statement} {response:?}")
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let output = plan.interface.outputs.values().next().unwrap();
        assert!(
            matches!(output.label, LabelExpr::Declared { .. }),
            "{statement}"
        );
    }
}
