//! Checks the correspondence between emitted sites, verifier answers and
//! the author's read locations across query and application boundaries.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, Limits, LockMode, compile_in_process,
    observations::{
        Access, Actual, Aspect, Bound, Context, Evidence, Observation, Source, analyze,
    },
};
use commonfabric_core_ir::plan::*;

fn compile(source: &str) -> Box<CompiledPlan> {
    let req = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        limits: Default::default(),
        edits: Default::default(),
        lock: None,
        lock_mode: LockMode::Init,
    };
    let response = compile_in_process(&req);
    let CompileResponse::Analyzed {
        executable: Some(result),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    result
}

const LIST: &str = r#"
import {pattern,type PatternState} from '@commonfabric/pattern-language';
interface Item {title:string; rank:number; active:boolean}
type State={items:Item[]; limit:number};
export const Board=pattern((s:PatternState<State>)=>({
    titles:s.items.filter(x=>x.active).toSorted((a,b)=>a.rank-b.rank).slice(0,s.limit).map(x=>x.title),
    total:s.items.filter(x=>x.active).length,
}));
"#;

#[test]
fn distinguishes_membership_sort_keys_window_bounds_and_payloads() {
    let compiled = compile(LIST);
    let before = compiled.clone();
    let report = analyze(&compiled, Limits::default()).unwrap();
    assert_eq!(analyze(&compiled, Limits::default()).unwrap(), report);
    assert_eq!(before, compiled);
    let p = &report.plans[0];
    let q = QueryId(compiled.updated_lock.exports.active["output:entry#Board.titles"]);
    let total = QueryId(compiled.updated_lock.exports.active["output:entry#Board.total"]);
    assert!(p.queries.iter().any(
        |((id, _), s)| *id == total && s.observations.iter().any(|o| o.aspect == Aspect::Count)
    ));
    let mut roles = vec![];
    for ((id, node), site) in &p.queries {
        if *id != q {
            continue;
        }
        let operator = &p.executable.queries[id].nodes[node.0 as usize].operator;
        for obs in &site.observations {
            if let Source::Function(f) = obs.source {
                roles.push(obs.aspect);
                assert!(p.contexts[&f].contains(&Context::Query((*id, *node), obs.aspect)));
            }
        }
        if let Operator::Window { .. } = operator {
            assert!(site.observations.iter().any(|o| matches!(
                o,
                Observation {
                    source: Source::Parameter(_),
                    aspect: Aspect::Slot
                }
            )));
            assert!(site.observations.iter().any(|o| o.aspect == Aspect::Order));
        }
    }
    assert_eq!(roles, [Aspect::Membership, Aspect::Order, Aspect::Payload]);
    assert!(
        p.instructions
            .values()
            .any(|site| site.observations.iter().any(|o| o.aspect == Aspect::Count))
    );
    let (i, flow) = compiled
        .flows
        .iter()
        .enumerate()
        .find(|(_, v)| v.sink == "output titles")
        .unwrap();
    let key = &p.flow_sites[i];
    assert_eq!(p.instructions[key].flow_indices, [i]);
    let debug = &p.debug.influences[key];
    assert_eq!(debug.len(), flow.value.len() + flow.branch.len());
    let mut matched = vec![];
    for (origin, reads) in &report.origins {
        let text = &LIST[origin.start as usize..(origin.start + origin.length) as usize];
        for read in reads.iter().filter(|r| r.flow == i) {
            assert!(
                debug
                    .iter()
                    .any(|item| item.span == read.span && item.kind == read.kind)
            );
            let (node, aspect, via) = match text {
                "s.items" => (0, Aspect::Membership, Evidence::LockName),
                "x.active" => (1, Aspect::Membership, Evidence::Function),
                "a.rank" | "b.rank" => (2, Aspect::Order, Evidence::Function),
                "s.limit" => (3, Aspect::Slot, Evidence::LockName),
                "x.title" => (4, Aspect::Payload, Evidence::Function),
                _ => panic!("unexpected read {text}"),
            };
            let site = (q, NodeId(node));
            assert!(
                read.queries
                    .iter()
                    .any(|m| m.site == site && m.aspect == aspect && m.via == via)
            );
            assert_eq!(p.queries[&site].flow_indices, [i]);
            matched.push(text);
        }
    }
    assert_eq!(
        matched,
        [
            "s.items", "x.active", "a.rank", "b.rank", "s.limit", "x.title"
        ]
    );
}

#[test]
fn unwrapping_an_optional_observes_the_payload_as_well_as_presence() {
    let compiled = compile(
        r#"
import {pattern,handler,type PatternState} from '@commonfabric/pattern-language';
type State={x?:number; y:number};
const copy=handler<void,State>((_,s)=>{s.y=s.x ?? 0;});
export const Board=pattern((s:PatternState<State>)=>({copy:copy(s)}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let mut seen = vec![];
    for (key, site) in &p.instructions {
        let mut block = &p.executable.functions[key.function.0 as usize].body;
        for step in key.block_path.as_chunks::<2>().0 {
            let Operation::If { yes, no, .. } = &block.instructions[step[0] as usize].operation
            else {
                panic!("expected a conditional for the default value")
            };
            block = if step[1] == 0 { &yes.body } else { &no.body };
        }
        let (operand, unwrap) = match block.instructions[key.instruction as usize].operation {
            Operation::OptionalIsSome { value } => (value, false),
            Operation::OptionalGet { value } => (value, true),
            _ => continue,
        };
        let source = Source::Value(operand);
        let mut expected = vec![Observation {
            aspect: Aspect::Absence,
            source,
        }];
        if unwrap {
            expected.push(Observation {
                aspect: Aspect::Payload,
                source,
            });
        }
        assert_eq!(site.observations, expected);
        seen.push(unwrap);
    }
    assert_eq!(seen, [false, true]);
}

#[test]
fn keeps_a_constant_payload_separate_from_the_chosen_destination() {
    let compiled = compile(
        r#"
import {pattern,handler,type PatternState} from '@commonfabric/pattern-language';
interface Item {flag:boolean; rank:number}
type State={items:Item[]};
const mark=handler<{i:number},State>((e,s)=>{
    const selected=s.items.find(x=>x.rank===e.i);
    if (selected) {selected.flag=true;}
});
export const Board=pattern((s:PatternState<State>)=>({mark:mark(s)}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let key = &p.flow_sites[0];
    assert!(!key.block_path.is_empty());
    assert!(compiled.flows[0].value.is_empty());
    assert!(
        compiled.flows[0]
            .destination
            .iter()
            .any(|read| read.read == "i")
    );
    let site = &p.instructions[key];
    assert_eq!(site.observations[0].aspect, Aspect::Slot);
    assert_eq!(site.observations[1].aspect, Aspect::Payload);
    assert_ne!(site.observations[0].source, site.observations[1].source);
    assert!(
        p.instructions
            .values()
            .any(|s| s.access == Some(Access::Seek))
    );
    assert!(
        p.instructions
            .values()
            .any(|s| s.observations.iter().any(|o| o.aspect == Aspect::Absence))
    );
    assert_eq!(
        p.bounds[&LabelTarget::SinkDestination { site: key.clone() }],
        Bound::Dynamic
    );
}

#[test]
fn maps_equal_payloads_to_distinct_slot_origins_in_their_own_arms() {
    let compiled = compile(
        r#"
import {pattern,handler,type PatternState} from '@commonfabric/pattern-language';
interface Item {flag:boolean}
type State={items:Item[]};
const mark=handler<{pick:boolean; first:Item; second:Item},State>((e,s)=>{
    if(e.pick) {e.first.flag=true;} else {e.second.flag=true;}
});
export const Board=pattern((s:PatternState<State>)=>({mark:mark(s)}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    assert_eq!(p.flow_sites.len(), 2);
    assert_ne!(p.flow_sites[0].block_path, p.flow_sites[1].block_path);
    for (index, name) in ["first", "second"].into_iter().enumerate() {
        let key = &p.flow_sites[index];
        let verdict = &compiled.flows[p.instructions[key].flow_indices[0]];
        assert!(verdict.value.is_empty());
        assert_eq!(verdict.destination[0].read, name);
        assert_eq!(verdict.branch[0].read, "pick");
    }
}

const CHILD: &str = r#"
import {type Confidential, UI,pattern,handler,type PatternState} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
interface Counter {count:Confidential<number,Team>}
const increment=handler<void,Counter>((_,s)=>{s.count=s.count+1;});
export const Button=pattern((s:PatternState<Counter>)=>({
    [UI]:<button onClick={increment(s)}>{s.count}</button>
}));
export const App=pattern((s:PatternState<Counter>)=>({[UI]:<Button count={s.count}/>}));
"#;

#[test]
fn separates_child_inputs_from_the_callers_column_and_writable_reference() {
    let compiled = compile(CHILD);
    let report = analyze(&compiled, Limits::default()).unwrap();
    let [child, parent] = report.plans.as_slice() else {
        panic!()
    };
    let application = parent.applications.values().next().unwrap();
    assert_eq!(application.targets, [0]);
    assert_eq!(child.plan_hash, compiled.links[0].plan_hash);
    assert_eq!(parent.plan_hash, compiled.plan_hash);
    let input = |path: &str| InputId(compiled.updated_lock.exports.active[path]);
    assert!(application.bindings.iter().any(|b| {
        b.input == input("state:entry#Button.count")
            && matches!(b.actual,
            Actual::Template(_,_,Binding::Input {input:id}) if id==input("state:entry#App.count"))
    }));
    assert!(application.bindings.iter().any(|b| {
        b.input == input("input:entry#Button.count")
            && matches!(b.actual, Actual::Template(_, _, Binding::Column { .. }))
    }));
    let inherited = report
        .origins
        .values()
        .flatten()
        .find(|r| r.plan == 0 && r.inherited)
        .unwrap();
    assert_eq!(inherited.input, Some(input("input:entry#App.count")));
    assert_eq!(report.inputs[&inherited.input.unwrap()], [1]);
    let policy = inherited.policy.unwrap();
    assert_eq!(report.policies[&policy], [0, 1]);
    assert_eq!(
        child.executable.policies[&policy],
        parent.executable.policies[&policy]
    );
    assert!(
        report
            .origins
            .values()
            .flatten()
            .any(|read| read.plan == 0 && !read.inherited && read.policy == Some(policy))
    );
}

#[test]
fn maps_effect_receivers_and_requests_and_keeps_grants_live() {
    let compiled = compile(
        r#"
import {pattern,handler,fetch,myRole,type PatternState,UI} from '@commonfabric/pattern-language';
type State={path:string};
const submit=handler<{value:string},State>(({value},s)=>{fetch({method:"POST",url:s.path,body:value});});
export default pattern((s:PatternState<State>)=>({
    submit:submit(s),[UI]:<span>{myRole()==="owner"?"Remove":"Read"}</span>
}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let (&effect, def) = p.executable.effects.iter().next().unwrap();
    assert!(p.contexts[&def.request].contains(&Context::Request(effect)));
    let receive = p.executable.handlers[&def.receiver].function;
    assert!(p.contexts[&receive].contains(&Context::Response(effect)));
    assert_eq!(
        p.bounds[&LabelTarget::EffectRequest { effect }],
        Bound::Dynamic
    );
    assert!(
        p.instructions
            .values()
            .any(|site| site.observations.contains(&Observation {
                aspect: Aspect::Slot,
                source: Source::Effect(effect)
            }))
    );
    let (key, _) = p
        .instructions
        .iter()
        .find(|(_, site)| site.observations.iter().any(|o| o.source == Source::Grants))
        .unwrap();
    assert!(
        p.contexts[&key.function]
            .iter()
            .any(|context| matches!(context,
                Context::Query((id,_),_) if p.executable.queries[id].viewer_dependent
            ))
    );
}

#[test]
fn rejects_broken_imports_mismatched_debug_evidence_and_exhaustion() {
    let mut compiled = compile(CHILD);
    let report = analyze(&compiled, Limits::default()).unwrap();
    let limits = Limits {
        work_budget: report.work - 1,
        ..Default::default()
    };
    assert_eq!(analyze(&compiled, limits).unwrap_err().rule, "D16");
    let invalid = |plan: &CompiledPlan| {
        assert_eq!(analyze(plan, Limits::default()).unwrap_err().rule, "PLAN-7")
    };
    compiled.links[0].flows[0].value[0].start += 1;
    invalid(&compiled);
    compiled.links[0].flows[0].value[0].start -= 1;
    compiled.links[0].debug_frame[0] ^= 1;
    invalid(&compiled);
    compiled.links[0].debug_frame[0] ^= 1;
    compiled.plan_hash[0] ^= 1;
    invalid(&compiled);
    compiled.plan_hash[0] ^= 1;
    compiled.links.clear();
    invalid(&compiled);
}

#[test]
fn reports_index_keys_order_and_identity_for_first_and_all_matches() {
    let compiled = compile(
        r#"
import {pattern,handler,type PatternState} from '@commonfabric/pattern-language';
interface Item {flag:boolean; rank:number}
type State={items:Item[];count:number};
const mark=handler<{i:number},State>((e,s)=>{
    const rank=e.i;
    const selected=s.items.find(x=>x.rank===rank);
    const matches=s.items.filter(x=>x.rank===rank);
    if (selected) {selected.flag=true;}
    s.count=matches.length;
});
export const Board=pattern((s:PatternState<State>)=>({mark:mark(s)}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let mut modes = vec![];
    for (key, site) in p
        .instructions
        .iter()
        .filter(|(_, s)| s.access == Some(Access::Seek))
    {
        let op = &p.executable.functions[key.function.0 as usize]
            .body
            .instructions[key.instruction as usize]
            .operation;
        let Operation::RowSeek {
            relation,
            index,
            first,
            ..
        } = *op
        else {
            panic!()
        };
        modes.push(first);
        let field = FieldId(compiled.updated_lock.fields[&relation.0].active["rank"]);
        for (aspect, source) in [
            (Aspect::Slot, Source::Index(relation, index)),
            (Aspect::Membership, Source::Field(relation, field)),
            (Aspect::Order, Source::Field(relation, field)),
            (Aspect::Order, Source::Relation(relation)),
            (Aspect::Slot, Source::Relation(relation)),
        ] {
            assert!(site.observations.contains(&Observation { aspect, source }));
        }
    }
    assert_eq!(modes, [true, false]);
}

#[test]
fn reports_the_field_and_live_grants_of_an_availability_probe() {
    let compiled = compile(
        r#"
import {pattern,isRefused,type PatternState} from '@commonfabric/pattern-language';
interface Item {flag:boolean}
type State={items:Item[];selected:Item};
export const Board=pattern((s:PatternState<State>)=>({restricted:isRefused(s.selected.flag)}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let relation = RelationId(compiled.updated_lock.relations.active["entry#Board.items"]);
    let field = FieldId(compiled.updated_lock.fields[&relation.0].active["flag"]);
    let probe = report.plans[0]
        .instructions
        .values()
        .find(|s| {
            s.observations.contains(&Observation {
                aspect: Aspect::Absence,
                source: Source::Field(relation, field),
            })
        })
        .unwrap();
    assert_eq!(probe.access, Some(Access::Point));
    assert!(probe.observations.contains(&Observation {
        aspect: Aspect::Control,
        source: Source::Grants
    }));
}

#[test]
fn keeps_the_private_scan_read_by_a_guarded_callback() {
    let compiled = compile(
        r#"
import {pattern,type PatternState,type Confidential,UI} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
interface Item {flag:boolean}
type State={items:Confidential<Item[],Team>;enabled:boolean};
export const Board=pattern((s:PatternState<State>)=>({[UI]:<span>{s.enabled?s.items.length:0}</span>}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let plan = &report.plans[0];
    let (key, scan) = plan
        .queries
        .iter()
        .find(|(_, s)| s.access == Some(Access::Scan))
        .unwrap();
    assert_ne!(key.0, plan.outputs.values().next().unwrap().source.0);
    assert_eq!(scan.flow_indices, [0]);
    let limits = Limits {
        max_nesting_depth: 0,
        ..Limits::default()
    };
    assert_eq!(analyze(&compiled, limits).unwrap_err().rule, "D16");
}

#[test]
fn rejects_invented_parent_inputs_and_policies() {
    for policy in [false, true] {
        let mut compiled = compile(CHILD);
        let read = &mut compiled.links[0].flows[0].value[0];
        if policy {
            read.policy = Some(u32::MAX);
        } else {
            read.input = Some(u32::MAX);
        }
        assert_eq!(
            analyze(&compiled, Limits::default()).unwrap_err().rule,
            "PLAN-7"
        );
    }
}

#[test]
fn distinguishes_a_point_lookup_from_a_scan_and_keeps_both_join_keys() {
    // Exercise the portable left join directly. The list in the source
    // already supplies the right-hand projection and its scanned relation.
    let mut compiled = compile(LIST);
    let mut plan = decode_plan(&compiled.with_debug()).unwrap();
    let p = &mut plan.executable;
    let id = QueryId(compiled.updated_lock.exports.active["output:entry#Board.titles"]);
    let mut query = p.queries[&id].clone();
    let Operator::Scan { relation } = query.nodes[0].operator else {
        panic!()
    };
    let item = p.relations[&relation].row_type;
    let reference = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Reference {
        kind: RefKind::RowRef { row_type: item },
    });
    let parameter = ParameterId(query.parameters.len() as u32);
    query.parameters.push(Parameter {
        id: parameter,
        ty: reference,
        source: ParameterSource::Caller,
    });
    let left = QueryEdge {
        node: NodeId(query.nodes.len() as u32),
        row_type: item,
    };
    query.nodes.push(QueryNode {
        row_type: item,
        operator: Operator::PointRead {
            relation,
            reference: QueryArgument::Parameter { id: parameter },
        },
    });
    let right = query.output.clone();
    let TypeDef::Row { mut fields } = p.types[item.0 as usize].clone() else {
        panic!()
    };
    let TypeDef::Row { fields: projection } = &p.types[right.row_type.0 as usize] else {
        panic!()
    };
    let (&title, value) = projection.iter().next().unwrap();
    let names = &compiled.updated_lock.fields[&relation.0].active;
    let key = FieldId(names["title"]);
    let matched = FieldId(0);
    fields.insert(matched, fields[&FieldId(names["active"])].clone());
    fields.insert(
        title,
        FieldType {
            optional: true,
            ..value.clone()
        },
    );
    let row_type = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Row { fields });
    let site = SiteId([42; 32]);
    query.output = QueryEdge {
        node: NodeId(query.nodes.len() as u32),
        row_type,
    };
    query.identity = ElementIdentity::Join {
        left: left.node,
        right: right.node,
        site,
    };
    query.nodes.push(QueryNode {
        row_type,
        operator: Operator::Join {
            left: left.clone(),
            right: right.clone(),
            on: vec![JoinKey {
                left: key,
                right: title,
            }],
            kind: JoinKind::Left { matched },
            site,
        },
    });
    let extra = QueryId(7);
    let join = query.output.node;
    p.queries.insert(extra, query);
    let artifact = commonfabric_core_compiler::emit::emit(p).unwrap();
    compiled.plan_bytes = artifact.bytes;
    compiled.plan_hash = artifact.hash.0;
    compiled.debug_frame = encode_plan(&plan)
        .unwrap()
        .split_off(compiled.plan_bytes.len());
    let report = analyze(&compiled, Limits::default()).unwrap();
    let nodes = &report.plans[0].queries;
    assert_eq!(nodes[&(extra, NodeId(0))].access, Some(Access::Scan));
    assert_eq!(nodes[&(extra, left.node)].access, Some(Access::Point));
    let observed = &nodes[&(extra, join)].observations;
    for source in [
        Source::Column(left.node, key),
        Source::Column(right.node, title),
    ] {
        assert!(observed.contains(&Observation {
            aspect: Aspect::Membership,
            source
        }));
    }
    assert!(observed.contains(&Observation {
        aspect: Aspect::Absence,
        source: Source::Node(right.node)
    }));
}

#[test]
fn counts_only_the_source_whose_length_a_helper_reads() {
    let compiled = compile(
        r#"
import {pattern,type PatternState} from '@commonfabric/pattern-language';
interface Item {rank:number}
type State={items:Item[]; others:Item[]};
const size=(xs:Item[],ys:Item[])=>xs.length;
const same=(xs:Item[])=>xs;
export const Board=pattern((s:PatternState<State>)=>({
    direct:size(s.items,s.others),
    returned:same(s.others).length,
}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let lock = &compiled.updated_lock;
    for (output, list) in [("direct", "items"), ("returned", "others")] {
        let q = QueryId(lock.exports.active[&format!("output:entry#Board.{output}")]);
        let nodes = &p.executable.queries[&q].nodes;
        let counted = p
            .queries
            .iter()
            .filter(|((id, _), _)| *id == q)
            .flat_map(|(_, site)| &site.observations)
            .filter(|o| o.aspect == Aspect::Count)
            .map(|o| {
                let Source::Node(node) = o.source else {
                    panic!("{o:?}")
                };
                let Operator::Scan { relation } = nodes[node.0 as usize].operator else {
                    panic!("{o:?}")
                };
                relation
            })
            .collect::<Vec<_>>();
        let relation = RelationId(lock.relations.active[&format!("entry#Board.{list}")]);
        assert_eq!(counted, [relation], "{output}");
    }
}

#[test]
fn a_search_target_ranker_and_index_decide_membership_as_well_as_order() {
    let compiled = compile(
        r#"
import {pattern,type PatternState,type Vector,nearest,searchText} from '@commonfabric/pattern-language';
interface Item {x:Vector<"numbers">; title:string}
type State={items:Item[]; target:Vector<"numbers">; text:string};
export const Board=pattern((s:PatternState<State>)=>({
    near:nearest(s.items,r=>r.x,s.target).slice(0,3).map(hit=>hit.row.title),
    found:searchText(s.items,s.text,{fields:row=>[row.title]}).slice(0,3).map(hit=>hit.row.title),
}));
"#,
    );
    let report = analyze(&compiled, Limits::default()).unwrap();
    let p = &report.plans[0];
    let lock = &compiled.updated_lock;
    let relation = RelationId(lock.relations.active["entry#Board.items"]);
    let both = [Aspect::Order, Aspect::Membership];
    let aspects = |site: &commonfabric_core_compiler::observations::Site, source: Source| {
        site.observations
            .iter()
            .filter(|o| o.source == source)
            .map(|o| o.aspect)
            .collect::<Vec<_>>()
    };
    let mut searches = 0;
    for (key @ (id, node), site) in &p.queries {
        let target = |argument: &QueryArgument| {
            let QueryArgument::Parameter { id } = *argument else {
                panic!("{argument:?}")
            };
            aspects(site, Source::Parameter(id))
        };
        match &p.executable.queries[id].nodes[node.0 as usize].operator {
            Operator::Nearest {
                index, target: t, ..
            } => {
                assert_eq!(target(t), both);
                assert_eq!(
                    aspects(site, Source::Index(relation, *index)),
                    [Aspect::Slot]
                );
                let x = FieldId(lock.fields[&relation.0].active["x"]);
                assert_eq!(aspects(site, Source::Field(relation, x)), both);
            }
            Operator::RecomputedSearch {
                function,
                target: t,
                ..
            } => {
                assert_eq!(target(t), both);
                assert_eq!(aspects(site, Source::Function(*function)), both);
                for aspect in both {
                    assert!(p.contexts[function].contains(&Context::Query(*key, aspect)));
                }
                let body = &p.executable.functions[function.0 as usize].body;
                let (at, keys, target) = body
                    .instructions
                    .iter()
                    .enumerate()
                    .find_map(|(i, instruction)| match instruction.operation {
                        Operation::SearchRanks { keys, target, .. } => Some((i, keys, target)),
                        _ => None,
                    })
                    .unwrap();
                let ranks = &p.instructions[&InstructionSite {
                    function: *function,
                    block_path: vec![],
                    instruction: at as u32,
                }];
                for value in [keys, target] {
                    assert_eq!(aspects(ranks, Source::Value(value)), both);
                }
            }
            _ => continue,
        }
        searches += 1;
    }
    assert_eq!(searches, 2);
}
