//! Which lists and counts of a collection become queries.

use super::request;
use commonfabric_core_compiler::{CompileResponse, compile_in_process};
use commonfabric_core_ir::plan::{
    ExecutablePlan, LabelExpr, Operator, QueryDef, Text, TypeDef, decode_hashed_executable,
};
use std::collections::BTreeSet;

/// Each is a query, so that it can use an index and update by row.
const LISTS: [&str; 51] = [
    "s.items.map(i=>i.text)",
    "s.items.map(i=>({text:i.text,at:i.at}))",
    "s.items.map(({text,at})=>({text,at}))",
    "s.items.map(({pair:[first]})=>first)",
    "s.linked.map(({link:{title}})=>title)",
    "s.items.map(i=>`${i.text} (${i.at})`)",
    "s.items.map(i=>i.done?\"done\":i.text)",
    "s.items.map(i=>i.note??\"none\")",
    "s.items.map(i=>i.labels.length)",
    "s.items.map(i=>shout(i.text))",
    "s.items.map(line)",
    "s.items.map(i=>line(i))",
    "s.items.map(i=>(i.done?i:i).text)",
    "s.items.map(i=>i)",
    "s.songs.map(i=>({song:i}))",
    "s.songs.map(i=>i.length)",
    "s.songs.toSorted((a,b)=>a.length-b.length).map(i=>i.title)",
    "s.songs.map(i=>i.next===undefined?i:i.next)",
    "s.songs.map(i=>i.next?i.next:i)",
    "s.linked.map(i=>i.link)",
    "s.items.map(()=>1)",
    "s.items.map(i=>({text:i.text,tags:s.tags.length}))",
    "s.items.map(i=>({pending:once(send,{text:i.text}).pending}))",
    "s.items.filter(i=>i.done).map(i=>i.text)",
    "s.items.filter(i=>!!i).map(i=>i.text)",
    "s.items.filter(i=>line(i)!==\"\").map(i=>i.text)",
    "s.items.filter(i=>i.done).filter(i=>i.at>2).map(i=>i.text)",
    "s.items.toReversed().map(i=>i.text)",
    "s.items.toSorted((a,b)=>b.at-a.at).map(i=>i.text)",
    "s.items.toSorted(({at:a},{at:b})=>b-a).map(i=>i.text)",
    "s.items.toSorted((a,b)=>newer(a,b)).map(i=>i.text)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,20)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,20).map(i=>i.text)",
    "s.items.slice(0,20).map(i=>i.text)",
    "s.items.slice(-3).map(i=>i.text)",
    // The callback or the bound reads another field.
    "s.items.map(i=>({text:i.text,here:i.group===s.current}))",
    "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
    "s.items.filter(i=>i.at>s.limit).map(i=>i.text)",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,s.limit).map(i=>i.text)",
    "s.tags.map(t=>({title:t.title,items:s.items.filter(i=>i.group===t.group).map(i=>i.text)}))",
    // The callback reads the viewer, or tests a value that can be missing.
    "s.items.map(i=>({text:i.text,role:myRole()}))",
    "s.items.map(i=>({text:i.text,people:members().length}))",
    "s.items.map(i=>({role:myRole(),here:i.group===s.current}))",
    "s.items.filter(()=>myRole()===\"owner\").map(i=>i.text)",
    "s.items.map(i=>({text:i.text,missing:missing(s.notes)}))",
    "s.items.map(i=>isUnavailable(s.board)?\"\":i.text)",
    "s.items.map(i=>isUnavailable(s.extra?.title)?\"\":i.text)",
    "s.songs.map(i=>isReady(i.title)?i.title:\"\")",
    "s.songs.filter(i=>!isRefused(i.title)).map(i=>i.title)",
    "s.linked.map(i=>isUnavailable(i.link)?\"\":i.link.title)",
    "s.linked.filter(i=>!isUnavailable(i.link)).map(i=>i.name)",
];

/// Each is a query whose last step reads only the number of its rows.
const COUNTS: [&str; 11] = [
    "s.songs.filter(i=>i.length>100).length",
    "s.items.filter(i=>i.done).length",
    "s.items.filter(({done})=>done).length",
    "s.items.filter(i=>i.note!==undefined&&i.note.length>2).length",
    "s.items.filter(i=>i.labels.includes(i.group)).length",
    "s.items.some(i=>i.done)",
    "s.items.every(i=>line(i)!==\"\")",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,3).length",
    "s.items.toSorted(({at:a},{at:b})=>b-a).length",
    "s.items.toSorted(newer).some(i=>i.done)",
    "s.linked.filter(i=>!isUnavailable(i.link)).length",
];

/// Each becomes one function over the whole collection.
const FUNCTIONS: [&str; 20] = [
    // A count takes no arguments.
    "s.items.filter(i=>i.at>s.limit).length",
    "s.items.filter(i=>s.tags.some(t=>t.group===i.group)).length",
    "s.items.filter(i=>i.done&&myRole()===\"owner\").length",
    // The query cannot take these bounds as arguments.
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,s.tags.length).map(i=>i.text)",
    "s.items.filter(i=>i.done).slice(0,s.limit*(s.current.length+1)).length",
    "s.items.toSorted((a,b)=>b.at-a.at).slice(0,members().length).map(i=>i.text)",
    "s.items.toReversed().slice(0,myRole()===\"owner\"?3:1).map(i=>i.text)",
    // The callback names the wish, or the member of an instance, that it tests.
    "s.items.map(i=>isUnavailable(s.board.title)?\"\":i.text)",
    "s.items.filter(i=>i.done||isUnavailable(s.board.title)).map(i=>i.text)",
    "s.items.map(i=>({text:i.text,ready:isReady(s.notes)}))",
    "s.items.map(i=>isUnavailable(s.notes)?\"\":i.text)",
    "s.items.some(i=>i.done&&isReady(s.notes))",
    // A query stage cannot hold these callbacks.
    "s.items.map((i,n)=>`${n} ${i.text}`)",
    "s.items.map(({text},n)=>`${n} ${text}`)",
    "s.songs.map((i,n)=>i.length+n)",
    "s.items.filter((_,n)=>n>2).map(i=>i.text)",
    "s.items.filter(late).length",
    "s.items.map(i=>{const text=i.text;return text.trim();})",
    "s.items.filter(i=>{const at=i.at;return at>2;}).length",
    "s.items.toSorted((a,b)=>{const by=b.at-a.at;return by;}).map(i=>i.text)",
];

fn build(statement: &str, list: &str) -> CompileResponse {
    let source = format!(
        r#"
import {{handler,isReady,isRefused,isUnavailable,members,myRole,once,pattern,principalOf,type Default,type InstanceRef,type PatternState,type Wish}} from '@commonfabric/pattern-language';
type Item={{text:string;done:boolean;at:number;group:string;note?:string;labels:string[];pair:[string,number]}};
type Tag={{group:string;title:string}};
type Linked={{name:string;link:Tag}};
interface Song {{title:string;length:number;next?:Song}}
interface State {{
  items:Default<Item[],[]>;
  tags:Default<Tag[],[]>;
  linked:Default<Linked[],[]>;
  songs:Default<Song[],[]>;
  board:InstanceRef<{{title:string}}>;
  extra?:InstanceRef<{{title:string}}>;
  saved:Default<{{copy:string}}[],[]>;
  current:Default<string,"a">;
  limit:Default<number,20>;
  notes?:Wish<{{title:string}}[],"space","notes">;
}}
const missing=(notes?:{{title:string}}[])=>isUnavailable(notes);
const shout=(text:string)=>text.toUpperCase();
const line=(item:Item)=>item.text;
const newer=(a:Item,b:Item)=>b.at-a.at;
const late=(item:Item,place?:number)=>item.at>(place??0);
function positive(n:number):number{{if(n<0)throw new Error("negative");return n;}}
const add=handler<{{text:string}},State>(({{text}},s)=>{{
  s.items.push({{text,done:false,at:1,group:"a",labels:[],pair:[text,1]}});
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

/// The query behind the exported list.
fn output(plan: &ExecutablePlan) -> &QueryDef {
    let (view, _) = plan
        .interface
        .outputs
        .iter()
        .find(|(_, output)| output.name.current == Text::from("list"))
        .unwrap();
    &plan.queries[&plan.views[view].query]
}

fn operators(plan: &ExecutablePlan) -> Vec<std::mem::Discriminant<Operator>> {
    let nodes = output(plan).nodes.iter();
    nodes
        .map(|node| std::mem::discriminant(&node.operator))
        .collect()
}

/// Calculates a value that no list uses.
const BESIDE: [&str; 3] = [
    "const other=20;",
    "const other=[s.current.trim()];",
    "const other=s.tags.map(t=>t.title);",
];

#[test]
fn an_expression_over_a_collection_is_a_query_where_its_stages_allow_it() {
    let function = *operators(&plan("", FUNCTIONS[0])).last().unwrap();
    let queries = LISTS.iter().chain(&COUNTS).map(|list| (list, true));
    let functions = FUNCTIONS.iter().map(|list| (list, false));
    for (list, query) in queries.chain(functions) {
        let whole = operators(&plan("", list)).contains(&function);
        assert_eq!(!whole, query, "{list}");
    }
}

/// XSPACE-37. An ordered count is one function there, because an upgrade
/// compares the order of the output that a bound reader has.
#[test]
fn a_count_without_an_order_keeps_its_query_beside_a_value_that_it_does_not_use() {
    let function = operators(&plan("", FUNCTIONS[0]));
    let last = COUNTS.into_iter().chain(["s.items.slice(0,3).length"]);
    for list in last {
        let ordered = ["toSorted", "slice"].iter().any(|kind| list.contains(kind));
        let alone = operators(&plan("", list));
        assert_ne!(alone, function, "{list}");
        for statement in BESIDE {
            let expected = if ordered { &function } else { &alone };
            let beside = operators(&plan(statement, list));
            assert_eq!(&beside, expected, "{statement} {list}");
        }
    }
}

/// Readers outside the pattern depend on the shape that an output has.
#[test]
fn a_list_beside_a_calculated_value_is_one_array_unless_a_query_must_serve_it() {
    let is_array = |plan: &ExecutablePlan| {
        let TypeDef::Row { fields } = &plan.types[output(plan).output.row_type.0 as usize] else {
            panic!()
        };
        let types = fields
            .values()
            .map(|field| &plan.types[field.ty.0 as usize]);
        types
            .collect::<Vec<_>>()
            .iter()
            .all(|ty| matches!(ty, TypeDef::Array { .. }))
    };
    for (list, array) in [
        ("s.items.map(i=>i.text)", true),
        ("s.items.map(i=>({text:i.text,at:i.at}))", true),
        ("s.items.filter(i=>i.at>s.limit).map(i=>i.text)", true),
        ("s.items.toSorted((a,b)=>b.at-a.at).map(i=>i.text)", true),
        (
            "s.items.filter(i=>i.group===s.current).map(i=>i.text)",
            false,
        ),
        ("s.items.toSorted((a,b)=>b.at-a.at).slice(0,20)", false),
        (
            "s.items.toSorted((a,b)=>b.at-a.at).slice(0,20).map(i=>i.text)",
            true,
        ),
    ] {
        assert!(!is_array(&plan("", list)), "{list}");
        for statement in BESIDE {
            assert_eq!(
                is_array(&plan(statement, list)),
                array,
                "{statement} {list}"
            );
        }
    }
}

#[test]
fn a_whole_row_carries_the_influence_of_each_column() {
    let reads = |list: &str| {
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = build("", list)
        else {
            panic!("{list}")
        };
        let flows = compiled.flows.into_iter();
        flows
            .filter(|flow| flow.sink == "output list")
            .flat_map(|flow| flow.value)
            .map(|influence| influence.read)
            .collect::<BTreeSet<_>>()
    };
    let item = ["at", "done", "group", "labels", "note", "pair", "text"].as_slice();
    let song = ["length", "next", "title"].as_slice();
    for (list, columns) in [
        ("s.items.map(i=>i)", item),
        ("s.songs.map(i=>i)", song),
        ("s.songs.map(i=>({songs:[i]}))", song),
        ("s.songs.map(i=>i.next===undefined?i:i.next)", song),
    ] {
        let reads = reads(list);
        assert!(
            columns.iter().all(|name| reads.contains(*name)),
            "{list} {reads:?}"
        );
    }
    for list in [
        "s.linked.map(i=>i.link)",
        "s.linked.map(i=>({link:i.link}))",
    ] {
        assert!(!reads(list).contains("name"), "{list}");
    }
}

#[test]
fn a_list_takes_its_rows_by_reference_only_where_a_field_is_not_enough() {
    let by_reference = |list: &str| {
        let plan = plan("", list);
        let scan = &output(&plan).nodes[0];
        matches!(
            plan.types[scan.row_type.0 as usize],
            TypeDef::Reference { .. }
        )
    };
    for list in [
        "s.items.map(i=>i.text)",
        "s.items.map(({text,pair:[first]})=>text+first)",
        "s.items.filter(i=>i.at>5).map(i=>i.text)",
        "s.items.toSorted((a,b)=>b.at-a.at).slice(0,3).map(i=>i.text)",
        "s.items.toSorted((a,b)=>b.at-a.at).map(i=>({by:principalOf(i,\"authored-by\")}))",
        // An upgrade compares the comparator, and installed plans have this one.
        "s.items.toSorted((a,b)=>b.at-a.at).slice(0,3).length",
    ] {
        assert!(!by_reference(list), "{list}");
    }
    for list in [
        "s.items.map(i=>line(i))",
        "s.items.toSorted((a,b)=>newer(a,b)).map(i=>i.text)",
        "s.items.filter(i=>line(i)!==\"\").length",
        // A count of whole rows would reach the memory limit of its query.
        "s.items.filter(i=>i.at>5).length",
        "s.items.some(i=>i.at>5)",
        "s.items.every(i=>i.at>5)",
    ] {
        assert!(by_reference(list), "{list}");
    }
}

#[test]
fn a_list_beside_a_value_that_can_throw_is_calculated_with_it() {
    let whole = operators(&plan("", "s.items.map((i,n)=>n)"));
    for list in [
        "s.items.map(i=>i.text)",
        "s.items.filter(i=>i.done).length",
        "s.items.some(i=>i.done)",
    ] {
        assert_ne!(operators(&plan("", list)), whole, "{list}");
        let beside = plan("const other=positive(s.limit);", list);
        assert_eq!(operators(&beside), whole, "{list}");
    }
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
        let CompileResponse::Analyzed { diagnostics, .. } = build("", list) else {
            panic!("{list}")
        };
        let [notice] = diagnostics.as_slice() else {
            panic!("{list} {diagnostics:?}")
        };
        assert_eq!(
            (notice.rule.as_str(), notice.message.as_str()),
            ("VIEW-11", message)
        );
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
fn a_refused_row_pattern_names_its_place() {
    for statement in ["", "const other=s.current.trim();"] {
        let list = "s.items.map(({text,note=\"none\"})=>text+note)";
        let CompileResponse::Rejected(diagnostics) = build(statement, list) else {
            panic!("{statement}")
        };
        assert_eq!(diagnostics[0].message, "use a fixed binding");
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
