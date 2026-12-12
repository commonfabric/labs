#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::*;
use commonfabric_core_ir::plan::{
    ExecutablePlan, FunctionKind, Operation, Scope, decode_hashed_executable,
};
use commonfabric_core_verify::verify_plan;
use std::time::Duration;

const COUNTER: &str = r#"
import {handler,pattern,UI,type Default,type PerSpace,type PerUser,type PerSession,type Verb} from '@commonfabric/pattern-language';
interface State { count:PerSpace<Default<number,0>>; step:PerUser<Default<number,1>>; seen:PerSession<Default<boolean,false>> }
const increment=handler<void,State>((_,s)=>{
    const step=s.step;
    const plus=(n:number)=>n+step;
    s.count=plus(s.count);
    s.seen=true;
});
const reset=handler<void,State>((_,s)=>{s.count=0;});
export const Counter=pattern<State,{increment:Verb<void>; reset:Verb<void>; doubled:number}>(s=>{
    const doubled=s.count*2;
    const add=increment(s);
    return {increment:add,reset:reset(s),doubled,[UI]:<div><span>{doubled}</span><button onClick={add}>Add</button><cf-button onClick={reset(s)}>Reset</cf-button></div>};
});
"#;

fn request(src: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), src.into())].into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    }
}
fn parity(r: &CompileRequest) -> CompileResponse {
    let local = compile_in_process(r);
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let child = worker
        .compile_isolated(r, Duration::from_secs(10), 256 << 20)
        .unwrap();
    assert_eq!(local.encode().unwrap(), child.encode().unwrap());
    local
}
fn accepted(r: &CompileRequest) -> (Box<CompiledPlan>, ExecutablePlan) {
    let response = parity(r);
    let CompileResponse::Analyzed {
        executable: Some(a),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, hash) = decode_hashed_executable(&a.plan_bytes).unwrap();
    let full = commonfabric_core_ir::plan::decode_plan(&a.with_debug()).unwrap();
    assert_eq!(full.executable, plan);
    assert_eq!(full.debug.unwrap().influences.len(), a.flows.len());
    assert_eq!(hash.0, a.plan_hash);
    assert_eq!(verify_plan(&plan).unwrap().hash(), hash);
    for v in &a.flows {
        if v.sink.starts_with("output ") {
            let block = &plan.functions[v.function as usize].body;
            assert!(matches!(
                block.instructions[v.instruction as usize].operation,
                Operation::RecordNew { .. }
            ));
        }
    }
    (a, plan)
}
fn refused(r: &CompileRequest, rule: &str) -> Diagnostic {
    let CompileResponse::Rejected(ds) = parity(r) else {
        panic!("expected {rule}")
    };
    assert_eq!(ds[0].rule, rule, "{ds:?}");
    ds.into_iter().next().unwrap()
}

#[test]
fn interactive_counter_has_verifiable_identical_bytes_in_both_hosts() {
    let (a, p) = accepted(&request(COUNTER));
    assert_eq!(p.handlers.len(), 2);
    assert_eq!(p.interface.verbs.len(), 2);
    assert_eq!(p.templates.len(), 1);
    assert_eq!(p.views.len(), 2);
    assert_eq!(p.interface.outputs.len(), 1);
    assert!(
        a.flows
            .iter()
            .any(|v| v.decision == flow::Decision::Allowed)
    );
    for scope in [Scope::PerUser, Scope::PerSpace, Scope::PerSession] {
        assert!(
            p.relations
                .values()
                .any(|r| r.scope == scope && r.fields.values().all(|f| f.default.is_some()))
        );
    }
    assert!(p.functions.iter().any(|f| {
        f.kind == FunctionKind::Pure
            && f.body.parameters.len() == 2
            && f.body
                .instructions
                .iter()
                .any(|i| matches!(i.operation, Operation::NumberArithmetic { .. }))
    }));
    let mut r = request(COUNTER);
    r.lock = Some(a.updated_lock.clone());
    r.lock_mode = LockMode::Check;
    assert_eq!(accepted(&r).0.plan_bytes, a.plan_bytes);
}

const SECRET: &str = r#"
import {handler,pattern,type Confidential,type MaxConfidentiality} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State = { secret:Confidential<number,Team>; visible:number }
function lookup(s:State):number{return s.secret;}
function read(s:State):number{return lookup(s);}
const copy=handler<void,State>((_,s)=>{if(read(s)>0){s.visible=1;}});
export const App=pattern<State>(s=>({copy:copy(s)}));
"#;
#[test]
fn flow_error_traces_branch_through_two_helpers() {
    let d = refused(&request(SECRET), "D18");
    assert!(
        d.message.contains("visible")
            && d.message.contains("secret")
            && d.message.contains("alice")
            && d.message.contains("main.tsx:5:")
            && d.message.contains("main.tsx:6:"),
        "{d:?}"
    );
    assert_eq!(d.line, 7);
}
#[test]
fn ceiling_allows_a_team_write() {
    let (a, p) = accepted(&request(
        &SECRET.replace("visible:number", "visible:MaxConfidentiality<number,Team>"),
    ));
    assert_eq!(p.policies.len(), 2);
    assert_eq!(a.flows[0].decision, flow::Decision::Allowed);
}
#[test]
fn debug_frame_tracks_helper_instructions_without_affecting_identity() {
    let source = SECRET.replace("visible:number", "visible:MaxConfidentiality<number,Team>");
    let (a, p) = accepted(&request(&source));
    let full = commonfabric_core_ir::plan::decode_plan(&a.with_debug()).unwrap();
    let debug = full.debug.unwrap();
    let read = &debug.influences.values().next().unwrap()[0];
    let span = &debug.spans[read.span as usize];
    assert_eq!(
        &source[span.start as usize..(span.start + span.length) as usize],
        "s.secret"
    );
    assert_eq!(read.call_chain.len(), 2);
    for site in &read.call_chain {
        let block = &p.functions[site.function.0 as usize].body;
        assert!(matches!(
            block.instructions[site.instruction as usize].operation,
            Operation::Call { .. }
        ));
    }
    let mut moved = request(&format!("\n{source}"));
    moved.lock = Some(a.updated_lock);
    moved.lock_mode = LockMode::Check;
    let (b, _) = accepted(&moved);
    assert_ne!(b.debug_frame, a.debug_frame);
    assert_eq!(b.plan_hash, a.plan_hash);
    assert_eq!(b.plan_bytes, a.plan_bytes);
}

#[test]
fn event_dependent_flows_keep_the_commit_check() {
    let src = SECRET.replace(
        "void,State>((_,s)=>{if(read(s)>0){s.visible=1;}",
        "{n:number},State>(({n},s)=>{s.visible=n;",
    );
    let (a, _) = accepted(&request(&src));
    assert_eq!(a.flows[0].decision, flow::Decision::DecidedAtRunTime);
}
#[test]
fn record_policies_cannot_be_erased_by_type_resolution() {
    refused(
        &request(&SECRET.replace("pattern<State>", "pattern<Confidential<State,Team>>")),
        "PLAN-50",
    );
}

#[test]
fn errors_publish_no_artifact() {
    refused(&request("export const x = ;"), "parse");
    refused(
        &request(&COUNTER.replace("s.count=0", "s.count=false")),
        "Type error",
    );
    refused(
        &request(&SECRET.replace("/atom/User", "/atom/Unknown")),
        "PLAN-50",
    );
    refused(
        &request(&COUNTER.replace("const doubled=", "s.count=1;const doubled=")),
        "Type error",
    );
}

const LIST: &str = r#"
import {handler,pattern,UI,type Default,type PerSpace} from '@commonfabric/pattern-language';
type Item={title:string;priority:Default<number,1>};
type State={items:PerSpace<Default<Item[],[]>>};
const add=handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List=pattern<State>(s=>({add:add(s),count:s.items.length,[UI]:<div>{s.items.length}</div>}));
"#;

#[test]
fn collection_allocations_survive_local_renaming_and_report_scans() {
    let (a, p) = accepted(&request(LIST));
    let site = |p: &ExecutablePlan| {
        p.functions
            .iter()
            .flat_map(|f| &f.body.instructions)
            .find_map(|i| {
                if let Operation::RowCreate { site, .. } = i.operation {
                    Some(site)
                } else {
                    None
                }
            })
            .unwrap()
    };
    assert!(a.diagnostics.iter().any(|d| d.rule == "VIEW-11"));
    assert_eq!(p.interface.relation_work.len(), 1);
    let mut r = request(&LIST.replace("title},s)=>{s.", "title},state)=>{\n state."));
    r.lock = Some(a.updated_lock);
    r.lock_mode = LockMode::Check;
    let (b, q) = accepted(&r);
    assert_eq!(site(&p), site(&q));
    assert_eq!(a.plan_hash, b.plan_hash);
    refused(
        &request(&LIST.replace(
            "s.items.push({title});",
            "s.items.push({title});s.items.push({title});",
        )),
        "PLAN-12",
    );
}

#[test]
fn checked_lock_rejects_changes_and_update_retires_without_reuse() {
    let (a, _) = accepted(&request(LIST));
    let rel = a.updated_lock.relations.active["entry#List.items"];
    let old = a.updated_lock.fields[&rel].active["priority"];
    let mut r = request(&LIST.replace(";priority:Default<number,1>", ""));
    r.lock = Some(a.updated_lock);
    r.lock_mode = LockMode::Check;
    refused(&r, "PLAN-11");
    r.lock_mode = LockMode::Update;
    let (b, _) = accepted(&r);
    assert!(b.updated_lock.fields[&rel].retired.contains(&old));
    r.lock = Some(b.updated_lock);
    r.modules.insert(r.entry.clone(), LIST.into());
    let (c, _) = accepted(&r);
    assert_ne!(c.updated_lock.fields[&rel].active["priority"], old);
}

#[test]
fn imports_and_helper_effects_are_resolved_through_symbols() {
    let src = r#"
import {pattern as start,handler,type Writable} from './api';
import {inc} from './lib';
type State={count:Writable<number>};
function step(x:Writable<number>):void {inc(x);}
const add=handler<void,State>((_,s)=>{step(s.count)});
export default start<State>(s=>({add:add(s),count:s.count.get()}));
"#;
    let mut r = request(src);
    r.modules.insert(
        "api.ts".into(),
        "export * from '@commonfabric/pattern-language';".into(),
    );
    r.modules.insert("lib.ts".into(),"import type {Writable} from './api';export function inc(x:Writable<number>):void{x.set(x.get()+1)}".into());
    let (_, p) = accepted(&r);
    let h = p.handlers.values().next().unwrap();
    assert_eq!(h.effects.writes_through_parameters.len(), 1);
    assert_eq!(h.effects.reads.through_parameters.len(), 1);
    r.modules.insert(
        r.entry.clone(),
        src.replace(
            "s=>({add:add(s),count:s.count.get()})",
            "s=>{step(s.count);return {}}",
        ),
    );
    refused(&r, "Type error");
}

#[test]
fn output_derivations_do_not_export_unrelated_template_columns() {
    let (a, p) = accepted(&request(COUNTER));
    assert!(a.diagnostics.iter().any(|d| d.rule == "CLIENT-50"));
    for output in p.interface.outputs.values() {
        let commonfabric_core_ir::plan::TypeDef::Row { fields } =
            &p.types[output.row_type.0 as usize]
        else {
            panic!()
        };
        assert_eq!(fields.len(), 1);
    }
    assert!(p.queries.values().all(|q| q.parameters.len() == 1));
}

#[test]
fn predicate_and_projection_read_distinct_fields_and_preserve_identity() {
    use commonfabric_core_ir::plan::{ElementIdentity, Operator};
    let source = LIST.replace(
        "count:s.items.length",
        "titles:s.items.filter(item=>item.priority>0).map(item=>item.title)",
    );
    let (_, p) = accepted(&request(&source));
    let q = p.queries.values().find(|q| q.nodes.len() == 3).unwrap();
    assert!(matches!(q.identity, ElementIdentity::Input { .. }));
    let Operator::Filter { predicate, .. } = q.nodes[1].operator else {
        panic!()
    };
    let Operator::Map { function, .. } = q.nodes[2].operator else {
        panic!()
    };
    let reads =
        |f: commonfabric_core_ir::plan::FunctionId| &p.functions[f.0 as usize].effects.reads.fields;
    assert_eq!(reads(predicate).len(), 1);
    assert_eq!(reads(function).len(), 1);
    assert_ne!(reads(predicate), reads(function));
    use commonfabric_core_ir::plan::{LabelExpr, LabelTarget};
    let query = p
        .queries
        .iter()
        .find(|(_, query)| query.nodes.len() == 3)
        .unwrap()
        .0;
    let label = &p.labels[&LabelTarget::ElementExistence {
        query: *query,
        node: q.output.node,
    }];
    let LabelExpr::Join { terms } = label else {
        panic!()
    };
    assert!(
        terms
            .iter()
            .any(|t| matches!(t,LabelExpr::Field{field} if reads(predicate).contains(field)))
    );
    assert!(
        !terms
            .iter()
            .any(|t| matches!(t,LabelExpr::Field{field} if reads(function).contains(field)))
    );
}

#[test]
fn indexed_confidential_type_and_unused_read_still_contribute_to_admission() {
    let src = SECRET
        .replace(
            "type State = { secret:Confidential<number,Team>",
            "type Source={secret:Confidential<number,Team>};type State = { secret:Source['secret']",
        )
        .replace(
            "if(read(s)>0){s.visible=1;}",
            "const hidden=s.secret;s.visible=1;",
        );
    let d = refused(&request(&src), "D18");
    assert!(
        d.message.contains("secret") && d.message.contains("branch"),
        "{d:?}"
    );
}

#[test]
fn private_predicate_reaching_public_titles_is_rejected() {
    let src=LIST.replace("type Item=", "type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];type Item=").replace("handler,pattern,UI,", "handler,pattern,UI,type Confidential,").replace("priority:Default<number,1>","priority:Confidential<number,Team>").replace("const add=handler<{title:string},State>(({title},s)=>{s.items.push({title});});","").replace("add:add(s),count:s.items.length","titles:s.items.filter(item=>item.priority>0).map(item=>item.title)");
    let d = refused(&request(&src), "D18");
    assert!(d.message.contains("titles") && d.message.contains("priority"));
}

#[test]
fn captured_event_columns_are_not_rendered_as_text() {
    let source = r#"
    import {handler,pattern,UI} from '@commonfabric/pattern-language';
    type State={count:number};
    const set=handler<{n:number},State>(({n},s)=>{s.count=n;});
    export default pattern<State>(s=>{const change=set(s);return {[UI]:<button onClick={()=>change({n:s.count})}>Save</button>}});
    "#;
    let (_, p) = accepted(&request(source));
    let template = p.templates.values().next().unwrap();
    assert!(template.holes.is_empty());
    let commonfabric_core_ir::plan::TemplateNode::Element { events, .. } = &template.root else {
        panic!()
    };
    assert_eq!(events.values().next().unwrap().arguments.len(), 1);
}

#[test]
fn unsupported_syntax_cannot_publish_partial_handlers() {
    refused(
        &request(&COUNTER.replace("s.count=0;", "if(s.seen){return;s.count=42;}")),
        "PLAN-61",
    );
    refused(
        &request(&COUNTER.replace("s.count=0;", "let x=0;s.count=x;")),
        "PLAN-61",
    );
}

#[test]
fn ballot_uses_the_voter_flag_to_guard_the_shared_total() {
    let src = r#"
import {pattern,handler,UI,type PerUser,type PerSpace,type Default} from '@commonfabric/pattern-language';
type Ballot={voted:PerUser<Default<boolean,false>>;total:PerSpace<Default<number,0>>};
const vote=handler<void,Ballot>((_,s)=>{if(s.voted){return;} s.total+=1;s.voted=true;});
export const Poll=pattern<Ballot>(s=>({vote:vote(s),total:s.total,[UI]:<button disabled={s.voted} onClick={vote(s)}>Vote</button>}));
"#;
    let (a, p) = accepted(&request(src));
    let h = p.handlers.values().next().unwrap();
    assert_eq!(h.effects.writes_through_parameters.len(), 2);
    assert!(
        a.flows
            .iter()
            .any(|v| v.sink == "write to total" && v.branch.iter().any(|i| i.read == "voted"))
    );
}
