//! A list has the same query wherever the pattern body leaves it alone.

use super::request;
use commonfabric_core_compiler::{CompileResponse, compile_in_process};
use commonfabric_core_ir::plan::{ExecutablePlan, Operator, Text, decode_hashed_executable};

/// Each expression over `s.items`.
const LISTS: [&str; 33] = [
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
    // A query stage cannot hold these callbacks.
    "s.items.map((i,n)=>`${n} ${i.text}`)",
    "s.items.filter((_,n)=>n>2).map(i=>i.text)",
    "s.items.map(i=>{const text=i.text;return text.trim();})",
    "s.items.filter(i=>{const at=i.at;return at>2;}).length",
    "s.items.toSorted((a,b)=>{const by=b.at-a.at;return by;}).map(i=>i.text)",
];

fn plan(statement: &str, list: &str) -> ExecutablePlan {
    let source = format!(
        r#"
import {{handler,once,pattern,type Default,type PatternState}} from '@commonfabric/pattern-language';
type Item={{text:string;done:boolean;at:number;group:string;note?:string;labels:string[]}};
type Tag={{group:string;title:string}};
interface State {{
  items:Default<Item[],[]>;
  tags:Default<Tag[],[]>;
  saved:Default<{{copy:string}}[],[]>;
  current:Default<string,"a">;
  limit:Default<number,20>;
}}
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
    let response = compile_in_process(&request(&source));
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
