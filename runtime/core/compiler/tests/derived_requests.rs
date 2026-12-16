#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::*;
use commonfabric_core_ir::plan::*;

const SOURCE: &str = r#"import { embed, pattern, type PerSpace } from "@commonfabric/pattern-language";
interface Input { query: PerSpace<string> }
export const Search = pattern<Input, { waiting: boolean }>(s => {
    const answer = embed({ sink: "encoder", text: s.query });
    return { waiting: answer.pending };
});"#;

fn compile(source: &str) -> CompileResponse {
    compile_in_process(&CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    })
}

fn accepted(source: &str) -> Box<CompiledPlan> {
    match compile(source) {
        CompileResponse::Analyzed {
            executable: Some(p),
            ..
        } => p,
        other => panic!("{other:?}"),
    }
}

#[test]
fn emits_verified_demand_rule_and_keyed_response() {
    let compiled = accepted(SOURCE);
    let plan = decode_plan(&compiled.with_debug()).unwrap();
    let p = &plan.executable;
    assert_eq!(
        commonfabric_core_verify::verify_plan(p).unwrap().hash().0,
        compiled.plan_hash
    );
    assert_eq!(p.effects.len(), 1);
    assert_eq!(p.rules.len(), 1);
    let (&effect, def) = p.effects.iter().next().unwrap();
    assert!(def.repeatable);
    assert_eq!(def.sink, Text::from("encoder"));
    let rule = &p.rules[&RuleId(effect.0)];
    let RuleTrigger::Demand { view } = rule.trigger else {
        panic!()
    };
    assert_eq!(p.views[&view].query, rule.query);
    let query = &p.queries[&rule.query];
    assert_eq!(p.types[query.parameters[1].ty.0 as usize], TypeDef::Bytes);
    let Operator::ApplyWithArguments { function, .. } = query.nodes[0].operator else {
        panic!()
    };
    assert!(
        p.functions[function.0 as usize]
            .calls
            .contains(&def.request)
    );
    let dispatch = &p.handlers[&rule.handler];
    assert!(dispatch.effects.effects.contains(&effect));
    assert!(
        matches!(p.functions[dispatch.function.0 as usize].body.instructions[0].operation,
        Operation::Enqueue{effect:e,..} if e==effect)
    );
    let response = &p.relations[&RelationId(effect.0)];
    assert_eq!(response.source, RelationSource::Stored);
    assert_eq!(response.row_type, def.response);
    for (i, ty) in [
        TypeDef::Bytes,
        TypeDef::Bytes,
        TypeDef::Bytes,
        TypeDef::Int,
        TypeDef::Int,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            p.types[response.fields[&FieldId(i as u32)].ty.ty.0 as usize],
            ty
        );
    }
    let debug = plan.debug.unwrap();
    let site = InstructionSite {
        function: dispatch.function,
        block_path: vec![],
        instruction: 0,
    };
    let call = debug.influences[&site]
        .iter()
        .find(|v| v.kind == InfluenceKind::Destination)
        .unwrap();
    let span = &debug.spans[call.span as usize];
    assert_eq!(
        &SOURCE[span.start as usize..(span.start + span.length) as usize],
        r#"embed({ sink: "encoder", text: s.query })"#
    );
    let mut changed = p.clone();
    changed.effects.get_mut(&effect).unwrap().repeatable = false;
    assert!(commonfabric_core_verify::verify_plan(&changed).is_err());
}

#[test]
fn rejects_non_repeatable_or_demand_disabled_at_the_exact_call() {
    for declaration in ["repeatable: false", "allow_demand: false"] {
        let source = SOURCE
            .replace("text: s.query", &format!("text: s.query, {declaration}"))
            .replace("const answer", "/* 😴 */ const answer");
        let CompileResponse::Rejected(errors) = compile(&source) else {
            panic!("admitted {declaration}")
        };
        let d = &errors[0];
        assert_eq!(d.rule, "EFFECT-21", "{errors:?}");
        assert!(d.message.contains("D14") && d.message.contains("handler"));
        assert_eq!(d.file, "main.ts");
        assert_eq!(d.line, 4);
        assert_eq!(
            d.column,
            1 + "    /* 😴 */ const answer = ".encode_utf16().count()
        );
    }
}

#[test]
fn freshness_is_an_executable_input_and_offsets_are_debug_only() {
    let source = SOURCE.replace("text: s.query", "text: s.query, freshness_interval_ms: 250");
    let plan = accepted(&source);
    assert_ne!(plan.plan_hash, accepted(SOURCE).plan_hash);
    assert_eq!(plan.plan_hash, accepted(&format!("\n\n{source}")).plan_hash);
    let CompileResponse::Rejected(errors) = compile(&source.replace("250", "0")) else {
        panic!()
    };
    assert_eq!(errors[0].rule, "EFFECT-27");
}

#[test]
fn a_verb_that_mutates_the_world_belongs_in_a_handler() {
    let source = r#"import {pattern, type Verb, type InstanceRef} from "@commonfabric/pattern-language";
interface Service { send: Verb<void> }
interface Input { service: InstanceRef<Service> }
export const App=pattern<Input,{done:boolean}>(s=>{
    s.service.send();
    return { done:true };
});"#;
    let CompileResponse::Rejected(errors) = compile(source) else {
        panic!()
    };
    assert_eq!(errors[0].rule, "EFFECT-21", "{errors:?}");
    assert_eq!((errors[0].line, errors[0].column), (5, 5));
}

#[test]
fn identical_requests_at_two_sites_have_distinct_locked_identities() {
    let source = SOURCE.replace(
        "return { waiting: answer.pending };",
        r#"const other = embed({ sink: "encoder", text: s.query });
    return { waiting: answer.pending || other.pending };"#,
    );
    let p = decode_plan(&accepted(&source).with_debug())
        .unwrap()
        .executable;
    let sites = p
        .rules
        .values()
        .map(|r| {
            let Operator::ApplyWithArguments { site, .. } = p.queries[&r.query].nodes[0].operator
            else {
                panic!()
            };
            site
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(sites.len(), 2);
    assert_eq!(p.effects.len(), 2);
}

#[test]
fn malformed_request_options_produce_diagnostics() {
    for request in [
        r#"fetch({ method: "POST" })"#,
        "fetch(...args)",
        "generateText(...args)",
        "llmDialog(...args)",
    ] {
        let source = format!(
            r#"import {{ pattern, fetch, generateText, llmDialog }} from "@commonfabric/pattern-language";
export const App = pattern<{{}}, {{ ok: boolean }}>(() => {{
    const args = [{{}}];
    const answer = {request};
    return {{ ok: true }};
}});"#
        );
        assert!(
            matches!(compile(&source), CompileResponse::Rejected(errors) if !errors.is_empty()),
            "{request}"
        );
    }
}

const TASKS: &str = r#"import { pattern, once, agent, handler, type PerUser, type PatternState } from "@commonfabric/pattern-language";
interface Task { text:string; ready:boolean; version:number }
interface State { tasks:Task[]; stamp:PerUser<string> }
const stamp=handler<{text:string},State>(({text},s)=>{s.stamp=text;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=stamp(s);
 return {send, tasks:s.tasks.map(task=>{
 const saved=once(send,task.ready?{text:task.text}:undefined,task.version);
 const run=agent<{answer:string}>({prompt:[task.text,"Please summarize"],inputs:{task:task,tasks:s.tasks},key:task.version,progress:true});
 return {saved:saved.pending, pending:run.pending,answer:run.result?.answer};
 })};
});"#;

#[test]
fn t_lang_30() {
    let compiled = accepted(TASKS);
    let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
    assert_eq!(plan.rules.len(), 2);
    assert!(plan.rules.values().all(|r| matches!(
        r.principal,
        RulePrincipal::Writer {
            scope: Scope::PerSpace,
            ..
        }
    )));
    assert_eq!(plan.effects.len(), 1);
    assert!(!plan.effects.values().next().unwrap().repeatable);
    for bad in [
        "once(send,{text:task.text},s.tasks)",
        "once(task.text,{text:task.text})",
        "once(send,{text:s.stamp})",
    ] {
        let source = TASKS.replace(
            "once(send,task.ready?{text:task.text}:undefined,task.version)",
            bad,
        );
        assert!(
            !matches!(
                compile(&source),
                CompileResponse::Analyzed {
                    executable: Some(_),
                    ..
                }
            ),
            "{bad}"
        );
    }
    // The verifier checks the link even if the plan did not come from
    // this compiler. A writer rule cannot be redirected to another sink.
    let mut redirected = plan.clone();
    redirected.effects.values_mut().next().unwrap().sink = "other".into();
    assert!(commonfabric_core_verify::verify_plan(&redirected).is_err());
    let mut missing = plan.clone();
    let rule = *missing.rules.keys().next().unwrap();
    missing.relations.remove(&RelationId(rule.0));
    assert!(commonfabric_core_verify::verify_plan(&missing).is_err());
    let mut unbudgeted = plan.clone();
    unbudgeted.rules.get_mut(&rule).unwrap().budget.effects = 0;
    assert!(commonfabric_core_verify::verify_plan(&unbudgeted).is_err());
    let bounded = accepted(&TASKS.replace("progress:true", "progress:true,ceiling:[]"));
    let bounded = decode_executable(&bounded.plan_bytes).unwrap();
    assert!(bounded.rules.values().any(|r| matches!(
        r.principal,
        RulePrincipal::Writer {
            ceiling: Some(_),
            ..
        }
    )));
    let scoped = TASKS.replace(
        "once(send,task.ready?{text:task.text}:undefined,task.version)",
        "once<PerUser<boolean>>(send,{text:s.stamp})",
    );
    accepted(&scoped.replace("agent<{answer:string}>", "agent<PerUser<{answer:string}>>"));
}
