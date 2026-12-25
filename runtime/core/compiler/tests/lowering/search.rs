use super::{accepted, request};
use commonfabric_core_compiler::{CompiledPlan, Diagnostic};
use commonfabric_core_ir::plan::*;

const STATE: &str = r#"
import {pattern,searchText,UI,type PatternState,type Default,type PerSession,type PerUser} from '@commonfabric/pattern-language';
type Item = {title:string; body:string; room:string; kind:"note"|"task"; done:boolean; rank:number; tags:string[]; topic?:string; hidden?:boolean};
type State = {
    items:Default<Item[],[]>;
    others:Default<Item[],[]>;
    mine:PerUser<Default<Item[],[]>>;
    room:PerSession<Default<string,"lobby">>;
    topic:PerSession<string|undefined>;
    least:PerSession<Default<number,0>>;
};
const LIMIT = 3;
const label = (r:{title:string}) => r.title.trim().toLowerCase();
const open = (rows:Item[]) => rows.filter(r=>!r.done);
"#;

/// Compiles one search and returns its plan, its output's query and the
/// notices at the search's call site.
fn search(rows: &str, options: &str) -> (Box<CompiledPlan>, ExecutablePlan, QueryDef) {
    let (compiled, plan) = accepted(&request(&format!(
        "{STATE}export default pattern((s:PatternState<State>)=>({{
            hits:searchText({rows},\"alpha\",{options}).map(hit=>hit.score)
        }}));"
    )));
    let (view, _) = plan
        .interface
        .outputs
        .iter()
        .find(|(_, out)| out.name.current == "hits".into())
        .unwrap();
    let query = plan.queries[&plan.views[view].query].clone();
    (compiled, plan, query)
}

fn sources(query: &QueryDef) -> Option<&[IndexedSearchSource]> {
    query.nodes.iter().find_map(|node| match &node.operator {
        Operator::IndexedSearch { sources, .. } => Some(&sources[..]),
        _ => None,
    })
}

fn recomputes(compiled: &CompiledPlan) -> Vec<&Diagnostic> {
    compiled
        .diagnostics
        .iter()
        .filter(|d| d.rule == "VIEW-11" && d.message.contains("recomputes"))
        .collect()
}

/// The one notice that names why a search reads all of its input.
fn reason<'a>(compiled: &'a CompiledPlan, search: &str) -> &'a str {
    let notices = recomputes(compiled);
    assert_eq!(notices.len(), 1, "{search}: {:?}", compiled.diagnostics);
    &notices[0].message
}

fn definition<'a>(plan: &'a ExecutablePlan, source: &IndexedSearchSource) -> &'a IndexDef {
    plan.relations
        .values()
        .find_map(|relation| relation.indexes.get(&source.index))
        .unwrap()
}

#[test]
fn t_search_15_a_filter_or_map_of_each_row_alone_reads_an_index() {
    // (rows, fields, whether a test comes before the first comparison, parts,
    // projected)
    for (rows, fields, filter, parts, project) in [
        (
            "s.items.map(r=>({text:r.title+r.body}))",
            "r=>[r.text]",
            false,
            0,
            true,
        ),
        ("s.items.filter(r=>!r.done)", "r=>[r.title]", true, 0, false),
        (
            "s.items.filter(r=>r.room===s.room)",
            "r=>[r.title,r.body]",
            false,
            1,
            false,
        ),
        (
            "s.items.filter(r=>s.room===r.room)",
            "r=>[r.title]",
            false,
            1,
            false,
        ),
        (
            "s.items.filter(r=>!r.done&&r.room===s.room&&r.rank>2)",
            "r=>[r.title]",
            true,
            2,
            false,
        ),
        (
            "s.items.filter(r=>r.room===s.room&&r.rank===s.least)",
            "r=>[r.title]",
            false,
            2,
            false,
        ),
        (
            "s.items.filter(r=>!r.done).map(r=>({text:r.title,room:r.room})).filter(r=>r.room===s.room).map(r=>({name:r.text}))",
            "r=>[r.name]",
            true,
            1,
            true,
        ),
        (
            "s.items.map(r=>({text:r.title,rank:r.rank})).filter(r=>r.rank>1)",
            "r=>[r.text]",
            true,
            0,
            true,
        ),
        // The rows of a map can hold the row they came from.
        (
            "s.items.map(r=>({note:r,text:r.title}))",
            "e=>[e.text,e.note.body]",
            false,
            0,
            true,
        ),
        (
            "s.items.filter(r=>label(r)!==\"\"&&r.rank>LIMIT)",
            "r=>[label(r)]",
            true,
            0,
            false,
        ),
        (
            "s.items.filter(r=>r.tags.includes(\"a\"))",
            "r=>[r.tags.join(\" \")]",
            true,
            0,
            false,
        ),
        (
            "s.items.filter(r=>{const t=r.title.trim();return t.length>2&&r.room===s.room;})",
            "r=>[r.title]",
            true,
            1,
            false,
        ),
        // A row without the optional value is in no part.
        (
            "s.items.filter(r=>r.topic===s.room)",
            "r=>[r.title]",
            true,
            1,
            false,
        ),
        (
            "s.items.filter(r=>r.room===s.room&&!r.hidden)",
            "r=>[r.title]",
            false,
            2,
            false,
        ),
        // The optional value is tested after the comparison before it.
        (
            "s.items.filter(r=>r.kind===s.room&&r.topic===s.room)",
            "r=>[r.title]",
            false,
            3,
            false,
        ),
        // The index holds that the test of a row failed.
        (
            "s.items.filter(r=>r.room===s.room&&\"x\".repeat(r.rank)!==\"\")",
            "r=>[r.title]",
            false,
            2,
            false,
        ),
        ("s.items", "r=>[r.title,r.topic??\"\"]", false, 0, false),
    ] {
        let (compiled, plan, query) = search(rows, &format!("{{fields:{fields}}}"));
        let Some([source]) = sources(&query) else {
            panic!("{rows}: {query:?}")
        };
        let IndexDef::Search {
            filter: only,
            parts: keys,
            spec: SearchSpec::Text { .. },
            ..
        } = definition(&plan, source)
        else {
            panic!("{rows}")
        };
        assert_eq!(only.is_some(), filter, "{rows}");
        assert_eq!((keys.len(), source.parts.len()), (parts, parts), "{rows}");
        assert_eq!(source.project.is_some(), project, "{rows}");
        assert!(recomputes(&compiled).is_empty(), "{rows}");
    }
}

#[test]
fn t_search_15_a_named_collection_and_computed_fields_read_an_index() {
    let (compiled, plan) = accepted(&request(&format!(
        "{STATE}export default pattern((s:PatternState<State>)=>{{
            const open=s.items.filter(r=>!r.done);
            const here=open.filter(r=>r.room===s.room);
            return {{
                hits:searchText(here,\"alpha\",{{fields:r=>[r.title.toLowerCase(),r.body],weights:[2,1],prefix:true}}).map(hit=>hit.score)
            }};
        }});"
    )));
    let query = plan
        .queries
        .values()
        .find(|query| sources(query).is_some())
        .expect("an indexed search");
    let IndexDef::Search {
        spec: SearchSpec::Text {
            weights, prefix, ..
        },
        ..
    } = definition(&plan, &sources(query).unwrap()[0])
    else {
        panic!("{query:?}")
    };
    assert_eq!(weights.as_ref().unwrap().len(), 2);
    assert!(prefix);
    assert!(recomputes(&compiled).is_empty());
}

#[test]
fn a_search_that_cannot_read_an_index_is_reported_with_its_reason() {
    let filters = format!("s.items{}", ".filter(r=>!r.done)".repeat(33));
    for (rows, fields, reason) in [
        ("s.items.filter(r=>r.rank>s.least)", "r=>[r.title]", "`===`"),
        (
            "s.items.filter(r=>r.room===s.room||r.done)",
            "r=>[r.title]",
            "`===`",
        ),
        (
            "s.items.map(r=>({text:r.title+s.room}))",
            "r=>[r.text]",
            "its own row",
        ),
        (
            "s.items.map(r=>({text:r.title,all:s.items.length}))",
            "r=>[r.text]",
            "its own row",
        ),
        (
            "s.items.filter(r=>s.others.some(o=>o.title===r.title))",
            "r=>[r.title]",
            "row alone",
        ),
        ("s.items", "r=>r.rank>1?[r.title]:[r.body]", "array literal"),
        (
            "s.items.toSorted((a,b)=>a.rank-b.rank)",
            "r=>[r.title]",
            "sorted",
        ),
        ("s.mine.filter(r=>r.rank>1)", "r=>[r.title]", "whole space"),
        (
            "s.items.flatMap(r=>r.tags.map(tag=>({tag})))",
            "r=>[r.tag]",
            "several elements",
        ),
        ("s.mine", "r=>[r.title]", "whole space"),
        (
            "s.items.filter(r=>r.topic===s.topic)",
            "r=>[r.title]",
            "`===`",
        ),
        (&filters, "r=>[r.title]", "more than 32"),
        ("s.items", "r=>[r.title],weights:[1,2]", "`weights`"),
        (
            "s.items.filter(r=>!r.done)",
            "r=>[r.title],weights:[1,2]",
            "`weights`",
        ),
    ] {
        let (compiled, plan, query) = search(rows, &format!("{{fields:{fields}}}"));
        assert!(sources(&query).is_none(), "{rows}: {query:?}");
        let notice = self::reason(&compiled, rows);
        assert!(notice.contains(reason), "{rows}: {notice}");
        // An attempt that was given up leaves no index for the writer to fill.
        assert!(
            plan.relations
                .values()
                .flat_map(|relation| relation.indexes.values())
                .all(|index| !matches!(index, IndexDef::Search { .. })),
            "{rows}"
        );
    }
}

/// What an index holds does not depend on who reads it or when. A search can
/// compare a value of the row with the viewer when it runs.
#[test]
fn a_filter_that_reads_the_viewer_or_the_day_is_not_part_of_an_index() {
    for (filter, compared) in [
        ("r.by===viewer", true),
        ("viewer===r.by", true),
        ("r.by===me", true),
        ("r.day===utcDay", false),
        ("r.by!==viewer", false),
        ("r.day<utcDay", false),
        ("r.by===viewer&&r.day+7>utcDay", false),
    ] {
        let (compiled, plan) = accepted(&request(&format!(
            "import {{pattern,searchText,type PatternState,type Default,type Principal}} from '@commonfabric/pattern-language';
            type Entry = {{text:string; day:number; by:Principal}};
            type State = {{entries:Default<Entry[],[]>}};
            export default pattern((s:PatternState<State>,{{viewer,utcDay}})=>{{
                const me=viewer;
                return {{
                    hits:searchText(s.entries.filter(r=>{filter}),\"alpha\",{{fields:r=>[r.text]}}).map(hit=>hit.score)
                }};
            }});"
        )));
        let indexes = plan.relations.values().flat_map(|r| r.indexes.values());
        let searches: Vec<_> = indexes
            .filter_map(|index| match index {
                IndexDef::Search { filter, parts, .. } => Some((*filter, parts.len())),
                _ => None,
            })
            .collect();
        if compared {
            assert_eq!(searches, [(None, 1)], "{filter}");
            assert!(recomputes(&compiled).is_empty(), "{filter}");
        } else {
            assert!(searches.is_empty(), "{filter}: {searches:?}");
            let notice = reason(&compiled, filter);
            assert!(notice.contains("`===`"), "{filter}: {notice}");
        }
    }
}

/// SEARCH-40. A search whose hits a function computes with reads all rows.
#[test]
fn a_search_inside_a_function_is_reported_with_its_reason() {
    let filters = |n| format!("s.items{}", ".filter(r=>!r.done)".repeat(n));
    for (rows, reason) in [
        ("s.items".to_owned(), "larger computation"),
        (filters(32), "larger computation"),
        (filters(33), "more than 32"),
        ("s.items.slice(0,3)".to_owned(), "sliced"),
        (
            "[...s.items.map(r=>({title:r.title})),...s.others.map(r=>({title:r.title}))]"
                .to_owned(),
            "joins several",
        ),
    ] {
        let (compiled, _) = accepted(&request(&format!(
            "{STATE}export default pattern((s:PatternState<State>)=>({{
                found:searchText({rows},\"alpha\",{{fields:r=>[r.title]}}).length>s.least
            }}));"
        )));
        let notice = self::reason(&compiled, &rows);
        assert!(notice.contains(reason), "{rows}: {notice}");
    }
}

/// SEARCH-40. An index knows the values of a row, not its place in the list or
/// what a function of the pattern does with the list.
#[test]
fn a_search_over_rows_that_a_function_computes_reads_all_rows() {
    for (rows, fields) in [
        ("s.items.map((r,i)=>({text:r.title,i}))", "r=>[r.text]"),
        ("s.items.filter((r,i)=>i>2)", "r=>[r.title]"),
        ("open(s.items)", "r=>[r.title]"),
    ] {
        let (compiled, _, query) = search(rows, &format!("{{fields:{fields}}}"));
        assert!(sources(&query).is_none(), "{rows}: {query:?}");
        let scans = |d: &Diagnostic| d.message.contains("scans an unbounded collection");
        assert!(compiled.diagnostics.iter().any(scans), "{rows}");
    }
}
