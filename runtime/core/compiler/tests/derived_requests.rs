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
    compile_in_process(&request(source))
}

fn request(source: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Limits::default(),
    }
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
        assert_eq!(d.file, "main.tsx");
        assert_eq!(d.line, 4);
        assert_eq!(
            d.column,
            1 + "    /* 😴 */ const answer = ".encode_utf16().count()
        );
    }
}

#[test]
fn freshness_is_an_executable_input_and_offsets_are_debug_only() {
    let source = SOURCE.replace(
        "text: s.query",
        "text: s.query, freshness_interval_ms: 60000",
    );
    let plan = accepted(&source);
    assert_ne!(plan.plan_hash, accepted(SOURCE).plan_hash);
    assert_eq!(plan.plan_hash, accepted(&format!("\n\n{source}")).plan_hash);
}

#[test]
fn a_freshness_interval_has_at_least_one_minute() {
    let generate = SOURCE
        .replace(
            "embed({ sink: \"encoder\", text: s.query })",
            "generateText({ prompt: s.query })",
        )
        .replace("embed", "generateText");
    for source in [SOURCE, &generate] {
        for (value, admitted) in [
            ("60000", true),
            ("59999", false),
            ("0", false),
            ("60000.5", false),
            ("s.query.length", false),
        ] {
            let request = format!("s.query, freshness_interval_ms: {value} }})");
            let source = source.replace("s.query })", &request);
            let refused = match compile(&source) {
                CompileResponse::Rejected(errors) => Some(errors),
                _ => None,
            };
            assert_eq!(refused.is_none(), admitted, "{value}: {refused:?}");
            let Some(errors) = refused else { continue };
            let line = source.lines().nth(3).unwrap();
            let column = 1 + line.find(value).unwrap();
            assert_eq!(errors[0].rule, "EFFECT-27", "{errors:?}");
            assert_eq!((errors[0].line, errors[0].column), (4, column), "{line}");
            assert!(errors[0].message.contains("one minute"), "{errors:?}");
        }
    }
}

#[test]
fn only_a_model_call_takes_a_key_and_not_a_list() {
    let call = |call: &str, name: &str| {
        SOURCE
            .replace("<string> }", "<string>; again?: PerSpace<number> }")
            .replace("embed({ sink: \"encoder\", text: s.query })", call)
            .replace("embed", name)
    };
    for key in ["s.query", "3", "{ of: s.query, more: true }"] {
        accepted(&call(
            &format!("generateText({{ prompt: \"a\", key: {key} }})"),
            "generateText",
        ));
    }
    for (source, message) in [
        (
            call(
                "generateText({ prompt: \"a\", key: [s.query] })",
                "generateText",
            ),
            "Use a scalar",
        ),
        (
            call(
                "generateText({ prompt: \"a\", key: s.again })",
                "generateText",
            ),
            "?? 0",
        ),
        (
            call("fetchText({ url: \"/a\", key: s.query })", "fetchText"),
            "key",
        ),
    ] {
        let CompileResponse::Rejected(errors) = compile(&source) else {
            panic!("admitted {source}")
        };
        assert!(errors[0].message.contains(message), "{errors:?}");
        assert_eq!(errors[0].line, 4, "{errors:?}");
    }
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

#[test]
fn a_request_names_the_response_headers_it_reads() {
    let page = |request: &str, read: &str| {
        format!(
            r#"import {{ pattern, fetch, fetchText }} from "@commonfabric/pattern-language";
export const App = pattern<{{}}, {{ out: string }}>(() => {{
    const page = {request};
    return {{ out: {read} }};
}});"#
        )
    };
    let listed = r#"fetch({ url: "/", responseHeaders: ["Link", "ETag"] })"#;
    let link = r#"page.result?.headers.get("Link") ?? """#;
    accepted(&page(listed, link));
    accepted(&page(
        r#"fetch({ url: "/" })"#,
        r#"page.result?.text ?? """#,
    ));
    accepted(&page(
        listed,
        r#"page.result === undefined ? "" : page.result.headers.get("Link") ?? """#,
    ));
    accepted(&page(listed, r#"page.result?.headers?.get("Link") ?? """#));
    accepted(&page(
        r#"fetch({ url: "/", responseHeaders: [] })"#,
        "page.error ?? \"\"",
    ));
    accepted(
        &page(listed, link)
            .replace("\n    return", "\n    const NAME = \"Link\";\n    return")
            .replace("get(\"Link\")", "get(NAME)"),
    );
    for (request, read, message) in [
        (
            listed,
            "page.result?.text.trim() ?? \"\"",
            "narrow the receiver before reading this field",
        ),
        (
            r#"fetch({ url: "/", responseHeaders: ["a b"] })"#,
            "page.error ?? \"\"",
            "`a b`. This is not the name of a header",
        ),
        (
            listed,
            r#"page.result?.headers.get("link") ?? """#,
            r#"lists "ETag", "Link""#,
        ),
        (r#"fetch({ url: "/" })"#, link, "This request lists none"),
        (
            listed,
            r#"page.result?.headers.get?.("Link") ?? """#,
            "unsupported optional call",
        ),
        (
            r#"fetch({ url: "/", responseHeaders: ["Set-Cookie"] })"#,
            "page.error ?? \"\"",
            "Cookies and authentication headers stay with the server",
        ),
        (
            r#"fetch({ url: "/", responseHeaders: ["Link", "link"] })"#,
            "page.error ?? \"\"",
            "`link` is listed twice",
        ),
        (
            r#"fetch({ url: "/", responseHeaders: ["a" + "b"] })"#,
            "page.error ?? \"\"",
            "literal name",
        ),
        (
            r#"fetch({ url: "/", responseHeaders: "Link" })"#,
            "page.error ?? \"\"",
            "List the response headers in the request",
        ),
        (
            &format!(
                r#"fetch({{ url: "/", responseHeaders: [{}] }})"#,
                r#""Link","#.repeat(33)
            ),
            "page.error ?? \"\"",
            "at most 32 response headers",
        ),
        (
            r#"fetchText({ url: "/", responseHeaders: ["Link"] })"#,
            "page.error ?? \"\"",
            "responseHeaders",
        ),
    ] {
        let CompileResponse::Rejected(errors) = compile(&page(request, read)) else {
            panic!("{request} {read}")
        };
        assert!(errors[0].message.contains(message), "{errors:?}");
    }
    // A handler sends its request and does not wait for the answer.
    let CompileResponse::Rejected(errors) = compile(
        r#"import { fetch, handler, pattern, UI, type PatternState } from "@commonfabric/pattern-language";
const load = handler<void, { n: number }>(() => { fetch({ url: "/", responseHeaders: ["Link"] }); });
export const App = pattern((s: PatternState<{ n: number }>) => ({ [UI]: <button onClick={load(s)}>Load</button> }));"#,
    ) else {
        panic!("a handler read a response header")
    };
    assert!(errors[0].message.contains("responseHeaders"), "{errors:?}");
    // The headers are not a value of their own that a row or an export holds.
    let source = page(listed, "page.result?.headers")
        .replace("fetchText }", "fetchText, type PatternState }")
        .replace(
            "pattern<{}, { out: string }>(()",
            "pattern((_: PatternState<{}>)",
        );
    let CompileResponse::Rejected(errors) = compile(&source) else {
        panic!("{source}")
    };
    assert!(
        errors[0].message.contains("response headers are not data"),
        "{errors:?}"
    );
}

/// The example in `docs/common/patterns/compiled.md`.
#[test]
fn a_view_shows_a_response_by_its_status() {
    let guide = include_str!("../../../../docs/common/patterns/compiled.md");
    let section = guide.split("## Read a response and its headers").nth(1);
    let example = section.unwrap().split("```tsx").nth(1).unwrap();
    accepted(example.split("```").next().unwrap());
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
fn rejects_an_empty_agent_prompt_array() {
    for empty in ["[]", "[] as string[]"] {
        let source = TASKS.replace(r#"[task.text,"Please summarize"]"#, empty);
        assert!(
            matches!(compile(&source), CompileResponse::Rejected(_)),
            "{empty}"
        );
    }
}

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

fn tasks_plan() -> ExecutablePlan {
    decode_executable(&accepted(TASKS).plan_bytes).unwrap()
}

#[test]
fn issue_checks_field_overrides_and_nested_bindings() {
    let mut p = tasks_plan();
    let q = p.rules.values().next().unwrap().query;
    let funcs = p.queries[&q].dependencies(&p).functions;
    let field = funcs
        .iter()
        .flat_map(|f| &p.functions[f.0 as usize].effects.reads.fields)
        .next()
        .unwrap()
        .clone();
    for scope in [Scope::PerSession, Scope::PerUser] {
        p.interface.field_scopes.insert(field.clone(), scope);
        assert!(!p.issue_scope_allows(&p.queries[&q], Scope::PerSpace));
        assert!(commonfabric_core_verify::verify_plan(&p).is_err());
    }
    p.interface.field_scopes.clear();
    let input = *p.inputs.keys().next().unwrap();
    let nested = QueryId(999);
    let mut child = p.queries[&q].clone();
    child.inputs.insert(ViewInput::Binding { input });
    p.queries.insert(nested, child);
    p.functions[funcs.first().unwrap().0 as usize]
        .effects
        .reads
        .queries
        .insert(nested);
    p.inputs.get_mut(&input).unwrap().scope = None;
    assert!(!p.issue_scope_allows(&p.queries[&q], Scope::PerSpace));
}

/// What an instance shows has the scope of the field that holds the instance.
#[test]
fn a_call_reads_an_instance_in_a_field() {
    let source = |field: &str, call: &str| {
        format!(
            r#"import {{pattern,handler,once,type Default,type InstanceRef,type PatternState,type PerUser}} from "@commonfabric/pattern-language";
interface Shelf {{items:{{text:string}}[]}}
interface State {{shelf:{field};saved:Default<{{text:string}}[],[]>}}
const save=handler<{{text:string}},State>(({{text}},s)=>{{s.saved.push({{text}});return true;}});
export const Reader=pattern((s:PatternState<State>)=>{{
 const send=save(s);
 return {{send,rows:s.shelf.items.map(item=>({{pending:{call}(send,{{text:item.text}}).pending}}))}};
}});"#
        )
    };
    let shared = "InstanceRef<Shelf>";
    let own = "PerUser<InstanceRef<Shelf>>";
    accepted(&source(shared, "once"));
    accepted(&source(own, "once<PerUser<boolean>>"));
    let refused = format!("{:?}", compile(&source(own, "once")));
    assert!(refused.contains("LANG-136"), "{refused}");
    assert!(refused.contains("PerUser"), "{refused}");
}

#[test]
fn issue_requires_exported_target() {
    let mut p = tasks_plan();
    let receiver = HandlerId(999);
    let rule = p
        .rules
        .values_mut()
        .find(|r| matches!(r.principal, RulePrincipal::Writer { agent: false, .. }))
        .unwrap();
    let mut hidden = p.handlers[&rule.handler].clone();
    hidden.exported_verb = None;
    p.handlers.insert(receiver, hidden);
    rule.handler = receiver;
    assert!(commonfabric_core_verify::verify_plan(&p).is_err());
}

#[test]
fn marker_rows_are_engine_owned() {
    for op in 0..3 {
        let mut p = tasks_plan();
        let (&id, rule) = p
            .rules
            .iter()
            .find(|(_, r)| matches!(r.principal, RulePrincipal::Writer { agent: false, .. }))
            .unwrap();
        let handler = p.handlers.get_mut(&rule.handler).unwrap();
        let marker = RelationId(id.0);
        {
            let effects = &mut handler.effects;
            match op {
                0 => {
                    effects.creates.insert(marker);
                }
                1 => {
                    effects.removes.insert(marker);
                }
                _ => {
                    effects.writes.insert(FieldUse {
                        relation: marker,
                        field: FieldId(0),
                    });
                }
            }
        }
        assert!(commonfabric_core_verify::verify_plan(&p).is_err(), "{op}");
    }
}

#[test]
fn issue_rejects_local_fields_and_handler_calls() {
    for ty in ["PerSession", "PerUser", "Presence"] {
        let source = TASKS
            .replace(
                "type PatternState",
                "type PerSession, type Presence, type PatternState",
            )
            .replace("text:string; ready", &format!("text:{ty}<string>; ready"));
        assert!(
            matches!(compile(&source), CompileResponse::Rejected(_)),
            "{ty}"
        );
    }
    let source = TASKS.replace("s.stamp=text;", "once(stamp(s),{text});");
    assert!(matches!(compile(&source), CompileResponse::Rejected(_)));
}

#[test]
fn once_asks_for_the_export_of_its_verb() {
    let source = TASKS.replace("return {send, tasks", "return {tasks");
    let CompileResponse::Rejected(errors) = compile(&source) else {
        panic!("accepted a call of a verb that is not exported")
    };
    let [error] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    assert_eq!(error.rule, "LANG-136");
    assert_eq!(
        error.message,
        "Return the verb that `once` calls from the pattern"
    );
    let line = source
        .lines()
        .position(|l| l.contains("once(send"))
        .unwrap();
    assert_eq!(error.line, line + 1);
}

#[test]
fn once_reads_shared_instance_fields_and_refuses_session_fields() {
    for (field, event, shared) in [
        (
            "source: InstanceRef<Source>",
            "{ text: s.source.title }",
            true,
        ),
        (
            r#"near: Wish<InstanceRef<Source>, "space", "near">"#,
            "isReady(s.near) ? { text: s.near.title } : undefined",
            true,
        ),
        (
            r#"draft: PerSession<Default<string, "">>"#,
            "{ text: s.draft }",
            false,
        ),
    ] {
        let source = r#"import { handler, isReady, once, pattern, type Default, type InstanceRef, type PatternState, type PerSession, type Wish } from "@commonfabric/pattern-language";
interface Source { title: string }
interface State { saved: Default<string, "">; FIELD }
const save = handler<{ text: string }, State>(({ text }, s) => { s.saved = text; });
export const Work = pattern((s: PatternState<State>) => {
    const sent = once(save(s), EVENT);
    return { save: save(s), waits: sent.pending };
});"#
            .replace("FIELD", field)
            .replace("EVENT", event);
        let mut imported = request("export { Work as default } from './other.tsx';");
        imported.modules.insert("other.tsx".into(), source.clone());
        for req in [request(&source), imported] {
            let result = compile_in_process(&req);
            if shared {
                assert!(
                    matches!(
                        result,
                        CompileResponse::Analyzed {
                            executable: Some(_),
                            ..
                        }
                    ),
                    "{result:?}"
                );
                continue;
            }
            let CompileResponse::Rejected(errors) = result else {
                panic!("accepted {event}")
            };
            let [error] = errors.as_slice() else {
                panic!("{errors:?}")
            };
            assert_eq!((error.rule.as_str(), error.line), ("LANG-136", 6));
            assert!(error.message.contains("session"), "{error:?}");
        }
    }
}

#[test]
fn issue_in_ui_has_an_independent_trigger() {
    let src = r#"import {pattern, handler, once, UI, type PatternState, type PerSession, type Default} from "@commonfabric/pattern-language";
interface State { title:Default<string,"a">; draft:PerSession<Default<string,"">> }
const save=handler<{text:string},State>(({text},s)=>{s.title=text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const saved=once(send,{text:s.title});
 return {send,[UI]:<div>{s.draft}{saved.pending}</div>};
});"#;
    let p = decode_executable(&accepted(src).plan_bytes).unwrap();
    let query = p.rules.values().next().unwrap().query;
    assert!(p.views.values().all(|v| v.query != query));
}

/// A page gives each issued event a query of its own, which scans the list as
/// the query of the page does.
#[test]
fn a_request_on_a_page_can_read_a_whole_list() {
    for read in [
        "s.orders.at(0)",
        "(s.open ? s.orders : []).at(0)",
        r#"s.orders.filter((o) => o.text !== "").at(0)"#,
        "last(s.orders)",
    ] {
        let source = r#"import { agent, pattern, UI, type Default, type PatternState } from "@commonfabric/pattern-language";
interface Order { text: string }
interface State { orders: Default<Order[], []>; open: Default<boolean, true>; who: Default<string, "Ada"> }
const last = (orders: readonly Order[]) => orders.at(-1);
export const Work = pattern((s: PatternState<State>) => {
    const order = READ;
    const run = agent<{ answer: string }>(
        order === undefined ? undefined : { prompt: [s.who, order.text], ceiling: [] });
    return { run, [UI]: <main>{s.who}</main> };
});"#
        .replace("READ", read);
        let plan = decode_executable(&accepted(&source).plan_bytes).unwrap();
        let query = &plan.queries[&plan.rules.values().next().unwrap().query];
        let Operator::Scan { relation } = query.nodes[0].operator else {
            panic!("{read}: {:?}", query.nodes)
        };
        let input = ViewInput::Relation { relation };
        assert!(query.inputs.contains(&input), "{read}");
    }
}

/// The request's own query passes a refused wish to the check in the pattern.
#[test]
fn a_request_on_a_page_can_read_a_wished_input_after_a_check() {
    let source = r#"import { agent, isReady, pattern, UI, type PatternState, type Wish } from "@commonfabric/pattern-language";
interface Order { text: string }
interface State { orders: Wish<Order[], "space", "orders">; name: Wish<string, "space", "name"> }
export const Work = pattern((s: PatternState<State>) => {
    const text = READ;
    const run = agent<{ answer: string }>(
        text === undefined ? undefined : { prompt: ["Help.", text], ceiling: [] });
    return { [UI]: <main>{run.pending}</main> };
});"#;
    for read in [
        "isReady(s.orders) ? s.orders.at(0)?.text : undefined",
        "isReady(s.name) ? s.name : undefined",
    ] {
        let plan = accepted(&source.replace("READ", read)).plan_bytes;
        let plan = decode_executable(&plan).unwrap();
        let rule = plan.rules.values().next().unwrap();
        let query = &plan.queries[&rule.query];
        // The guards are of the one wished input that the request reads.
        let guarded = query.guards.iter().map(|guard| {
            let mut parameters = query.parameters.iter();
            let read = parameters.find(|p| p.id == guard.parameter).unwrap();
            read.source.clone()
        });
        let mut guarded: Vec<_> = guarded.collect();
        guarded.dedup();
        assert_eq!(guarded.len(), 1, "{read}: {guarded:?}");
    }
    // The check can also stand in the request itself.
    let direct = source
        .replace(
            "text === undefined ? undefined",
            "!isReady(s.name) ? undefined",
        )
        .replace("text], c", "s.name], c")
        .replace("READ", r#""x""#);
    accepted(&direct);
    let unchecked = source.replace("READ", "s.orders.at(0)?.text");
    let refused = format!("{:?}", compile(&unchecked));
    assert!(
        refused.contains("handle refusal before reading"),
        "{refused}"
    );
}

/// A wished list is an argument of the query and a stored one is a source,
/// whichever name comes first.
#[test]
fn a_wished_list_can_stand_before_a_stored_one() {
    for name in ["a", "z"] {
        let source = r#"import { isReady, pattern, UI, type Default, type PatternState, type Wish } from "@commonfabric/pattern-language";
interface Order { text: string }
interface State { orders: Default<Order[], []>; NAME: Wish<Order[], "space", "orders"> }
export const Work = pattern((s: PatternState<State>) => {
    const count = (isReady(s.NAME) ? s.NAME.length : 0) + s.orders.length;
    return { count, [UI]: <main>{count}</main> };
});"#;
        accepted(&source.replace("NAME", name));
    }
}

/// The rule of a request cannot run the query of a function with a parameter.
/// A request gets a query of its own if the pattern has no other for it.
#[test]
fn a_request_that_only_functions_read_gets_one_query() {
    let waits = "waits: sent.pending";
    let area = "area: (q: { text: string }) => `${q.text}${sent.pending}`";
    let other = "other: (q: { text: string }) => sent.pending ? q.text : \"\"";
    let unrelated = "unrelated: (q: { text: string }) => `${q.text}${s.order}`";
    for exports in [
        vec![area],
        vec![area, waits],
        vec![area, other, unrelated],
        vec![area, other, unrelated, waits],
    ] {
        let source = SILENT.replace("EXPORTS", &exports.join(", "));
        let plan = executable(&source);
        let usable: Vec<_> = plan.rules.keys().map(|&id| usable(&plan, id)).collect();
        let rules = plan.rules.values();
        let run: Vec<_> = rules.map(|rule| vec![rule.query]).collect();
        assert_eq!(usable, run, "{exports:?}");
    }
}

const SILENT: &str = r#"import { handler, once, pattern, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
interface State { order: Default<string, "">; orders: Default<{ text: string }[], []>; mine: PerUser<Default<string, "">>; got: Default<string, "">; noted: PerUser<Default<string, "">> }
const take = handler<{ text: string }, State>(({ text }, s) => { s.got = text; });
const note = handler<{ text: string }, State>(({ text }, s) => { s.noted = text; });
export const Work = pattern((s: PatternState<State>) => {
    const send = take(s);
    const tell = note(s);
    const sent = once(send, s.order === "" ? undefined : { text: s.order });
    return { send, tell, EXPORTS };
});"#;

fn executable(source: &str) -> ExecutablePlan {
    let compiled = accepted(source);
    decode_plan(&compiled.with_debug()).unwrap().executable
}

/// The queries that the rule `id` can run.
fn usable(plan: &ExecutablePlan, id: RuleId) -> Vec<QueryId> {
    let queries = plan.queries.iter();
    let usable = queries.filter(|(_, q)| q.issues(plan, id) && !q.takes_arguments());
    usable.map(|(&query, _)| query).collect()
}

/// The query of a later request also computes the request that it depends on,
/// with inputs that the earlier one cannot have.
#[test]
fn a_new_query_leaves_the_rule_of_an_earlier_request_alone() {
    let depends = r#"
    const told = once<PerUser<boolean>>(tell, sent.pending ? undefined : { text: s.mine });
    return { send, tell, "#;
    let source = SILENT.replace("\n    return { send, tell, ", depends);
    let area = "area: (q: { text: string }) => `${q.text}${told.pending}`";
    for exports in [&format!("waits: sent.pending, {area}"), area] {
        let plan = executable(&source.replace("EXPORTS", exports));
        let rule = |scope| {
            let mut rules = plan.rules.iter();
            let found = rules.find(|(_, rule)| {
                matches!(rule.principal, RulePrincipal::Writer { scope: s, .. } if s == scope)
            });
            let (&id, rule) = found.unwrap();
            (id, rule.query)
        };
        let ((sent, first), (told, second)) = (rule(Scope::PerSpace), rule(Scope::PerUser));
        assert!(usable(&plan, sent).contains(&first), "{exports}");
        assert!(usable(&plan, told).contains(&second), "{exports}");
        assert!(!plan.queries[&first].issues(&plan, told), "{exports}");
    }
}

#[test]
fn a_request_for_each_row_that_only_a_function_reads_has_a_query() {
    let each = r#"
    const each = s.orders.map((order) => once(send, { text: order.text }, order.text));
    return { send, tell, "#;
    let source = SILENT.replace("\n    return { send, tell, ", each).replace(
        "EXPORTS",
        "area: (q: { text: string }) => `${q.text}${each.some((one) => one.pending)}`, \
         waits: sent.pending",
    );
    let plan = executable(&source);
    for (&id, rule) in &plan.rules {
        assert!(usable(&plan, id).contains(&rule.query));
    }
}

/// Its name in the lock has the constant and the handler, and no position.
#[test]
fn a_request_that_only_a_function_reads_keeps_its_identifier() {
    let area = |read: &str| format!("area: (q: {{ text: string }}) => `${{q.text}}${{{read}}}`");
    let one = SILENT.replace("EXPORTS", &area("sent.pending"));
    let before =
        "    const told = once<PerUser<boolean>>(tell, { text: s.mine });\n    const sent = ";
    let two = SILENT
        .replace("    const sent = ", before)
        .replace("EXPORTS", &area("sent.pending || told.pending"));
    assert_ne!(one, two);

    let lock = accepted(&one).updated_lock.clone();
    let number = |lock: &PlanLock| {
        let mut names = lock.relations.active.iter();
        let found = names.find(|(name, _)| name.ends_with("/const:sent/once:take"));
        *found.expect("the request has a name").1
    };
    let first = number(&lock);
    let compiled = compile_in_process(&CompileRequest {
        lock: Some(lock),
        lock_mode: LockMode::Update,
        ..request(&two)
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compiled
    else {
        panic!("{compiled:?}")
    };
    assert_eq!(number(&compiled.updated_lock), first);
    let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
    assert_eq!(plan.rules.len(), 2);
    for (&id, rule) in &plan.rules {
        assert!(usable(&plan, id).contains(&rule.query));
        let shared = matches!(
            rule.principal,
            RulePrincipal::Writer {
                scope: Scope::PerSpace,
                ..
            }
        );
        assert_eq!(shared, id == RuleId(first));
    }
}

/// A request that a function itself makes can use the parameter, so no rule
/// can run it.
#[test]
fn a_request_that_is_never_sent_has_a_notice() {
    let inside = r#"area: (q: { text: string }) => `${once(send, { text: q.text }).pending}`"#;
    let waits = "waits: sent.pending";
    let source = SILENT.replace("EXPORTS", &format!("{inside}, {waits}"));
    let found = |source: &str| {
        let CompileResponse::Analyzed { diagnostics, .. } = compile(source) else {
            panic!("{source}")
        };
        let mut found = diagnostics.iter();
        found.any(|d| d.severity == Severity::Notice && d.message.contains("never sent"))
    };
    assert!(found(&source));
    assert!(!found(&SILENT.replace("EXPORTS", waits)));
}

/// The request's own query has the inputs of the queries that its event runs.
#[test]
fn a_request_on_a_page_can_read_an_answer_and_instances() {
    for (read, text) in [
        ("generateText({ prompt: s.who })", "read.result"),
        (
            r#"fetchText({ url: "https://example.com" })"#,
            "read.result",
        ),
        (
            r#"s.shops.find((shop) => shop.name === "North")"#,
            "read?.name",
        ),
    ] {
        for request in [
            "once(send, TEXT ? { text: TEXT } : undefined)",
            "agent<{ answer: string }>(TEXT ? { prompt: TEXT, ceiling: [] } : undefined)",
        ] {
            let source = r#"import { agent, fetchText, generateText, handler, once, pattern, UI, type Default, type Members, type PatternState } from "@commonfabric/pattern-language";
interface Shop { name?: string }
interface State { who: Default<string, "Ada">; got: Default<string, "">; shops: Members<Shop> }
const take = handler<{ text: string }, State>(({ text }, s) => { s.got = text; });
export const Work = pattern((s: PatternState<State>) => {
    const send = take(s);
    const read = READ;
    const run = REQUEST;
    return { send, waits: run.pending, [UI]: <main>{s.who}</main> };
});"#
                .replace("REQUEST", request)
                .replace("READ", read)
                .replace("TEXT", text);
            accepted(&source);
        }
    }
}

#[test]
fn generation_cannot_depend_on_session_state() {
    for request in [
        "generateText({prompt:s.draft})",
        "generateText({prompt:alias})",
        r#"s.draft === "" ? generateText({prompt:"write"}) : generateText({prompt:"skip"})"#,
        r#"generateObject<{name:string}>({prompt:"write",context:{draft:s.draft}})"#,
    ] {
        let source = format!(
            r#"import {{pattern,generateText,generateObject,type PatternState,type PerSession,type Default}} from "@commonfabric/pattern-language";
export const Draft=pattern((s:PatternState<{{draft:PerSession<Default<string,"hello">>}}>)=>{{
    const {{alias}}={{alias:s.draft}};
    const reply={request};
    return {{pending:reply.pending}};
}});"#
        );
        let CompileResponse::Rejected(errors) = compile(&source) else {
            panic!("accepted {request}")
        };
        let diagnostic = errors.iter().find(|e| e.rule == "CLIENT-56").unwrap();
        for term in [
            "has no tab-only mode",
            "PerSession",
            "condition",
            "PerUser",
            "PerSpace",
            "across tabs",
            "confidentiality",
        ] {
            assert!(
                diagnostic.message.contains(term),
                "{request}: {diagnostic:?}"
            );
        }
    }
}

fn mixed_request(body: &str) -> String {
    format!(
        r#"import {{pattern,generateText,type PatternState,type PerUser,type PerSession,type Default}} from "@commonfabric/pattern-language";
type State={{title:PerUser<Default<string,"title">>,draft:PerSession<Default<string,"draft">>}};
export const Note=pattern((s:PatternState<State>)=>{{
    {body}
    return {{pending:reply.pending}};
}});"#
    )
}

#[test]
fn generation_rejects_helpers_capturing_session_state() {
    for body in [
        "const draft=s.draft; function prompt() {return draft;} const reply=generateText({prompt:prompt()});",
        "const {title,draft}=s; const reply=generateText({prompt:draft});",
    ] {
        for result in [
            check_types(&request(&mixed_request(body))),
            compile(&mixed_request(body)),
        ] {
            let CompileResponse::Rejected(errors) = result else {
                panic!("accepted {body}")
            };
            assert!(errors.iter().any(|e| e.rule == "CLIENT-56"), "{errors:?}");
        }
    }
}

#[test]
fn generation_retains_only_the_used_input_scope() {
    for body in [
        "const {title,draft}=s; const reply=generateText({prompt:title});",
        "function prompt() {const unused=s.draft; return s.title;} const reply=generateText({prompt:prompt()});",
        "function prompt() {const {title,draft}=s; return title;} const reply=generateText({prompt:prompt()});",
        "const title=s.title; function prompt() {return title;} const reply=generateText({prompt:prompt()});",
    ] {
        let mut plan = decode_executable(&accepted(&mixed_request(body)).plan_bytes).unwrap();
        let query = &plan.queries[&plan.rules.values().next().unwrap().query];
        let [
            Parameter {
                source: ParameterSource::Input { input },
                ..
            },
        ] = query.parameters.as_slice()
        else {
            panic!("{:?}", query.parameters)
        };
        assert_eq!(plan.inputs[input].scope, Some(Scope::PerUser));
        assert!(
            plan.inputs
                .values()
                .any(|i| i.scope == Some(Scope::PerSession))
        );
        commonfabric_core_verify::verify_plan(&plan).unwrap();
        plan.inputs.get_mut(input).unwrap().scope = Some(Scope::PerSession);
        assert!(commonfabric_core_verify::verify_plan(&plan).is_err());
    }
}

#[test]
fn request_projection_rejects_retained_session_inputs() {
    let source =
        mixed_request("const reply=fetchText({url:s.draft});").replace("generateText", "fetchText");
    let CompileResponse::Rejected(errors) = compile(&source) else {
        panic!("accepted session URL")
    };
    let diagnostic = errors.iter().find(|e| e.rule == "CLIENT-56").unwrap();
    assert!(diagnostic.message.contains("across tabs"), "{diagnostic:?}");
    assert!(
        diagnostic.message.contains("confidentiality"),
        "{diagnostic:?}"
    );
}

#[test]
fn a_request_and_an_event_can_depend_on_the_start_of_a_period() {
    let source = r#"import {pattern,handler,once,generateText,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={due:number;sent:Default<string,"">};
const remind=handler<{text:string},State>(({text},s)=>{s.sent=text;});
export const App=pattern((s:PatternState<State>,{time})=>{
    const send=remind(s);
    const greeting=generateText({prompt:`Greet a visitor. The time is ${time({hours:1})}.`});
    return {
        send, waiting:greeting.pending,
        reminded:once(send,s.due<=time({minutes:1})?{text:"It is due."}:undefined).pending,
    };
});"#;
    let compiled = accepted(source);
    let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
    let mut periods: Vec<_> = plan
        .rules
        .values()
        .flat_map(|rule| &plan.queries[&rule.query].inputs)
        .filter_map(|input| match input {
            ViewInput::TimeBucket { seconds } => Some(*seconds),
            _ => None,
        })
        .collect();
    periods.sort();
    assert_eq!(periods, [60, 3600]);
}

const REVIEWS: &str = r#"import {pattern,handler,once,generateObject,type PatternState} from "@commonfabric/pattern-language";
interface Review { text:string; topic?:string }
interface State { reviews:Review[] }
interface Topic { topic:string }
const classify=handler<{review:Review;topic:string},State>(({review,topic},s)=>{review.topic=topic;});
export const Reviews=pattern((s:PatternState<State>)=>{
 const save=classify(s);
 return {save, reviews:s.reviews.map(review=>{
  const answer=generateObject<Topic>({prompt:review.text});
  const saved=once(save,answer.result?{review,topic:answer.result.topic}:undefined,review.text);
  return {topic:review.topic,waiting:saved.pending};
 })};
});"#;

#[test]
fn t_effect_9_a_request_per_row_is_one_rule() {
    let source = REVIEWS
        .replace(
            "  const saved=once(save,answer.result?{review,topic:answer.result.topic}:undefined,review.text);\n",
            "",
        )
        .replace("saved.pending", "answer.pending");
    let plan = decode_executable(&accepted(&source).plan_bytes).unwrap();
    assert_eq!(plan.effects.len(), 1);
    assert_eq!(plan.rules.len(), 1);
    // The response is read by its key, so no input holds it.
    assert_eq!(plan.inputs.len(), 1);
    let (&id, rule) = plan.rules.iter().next().unwrap();
    assert!(plan.reply(id).is_some());
    let [parameter] = plan.queries[&rule.query].parameters.as_slice() else {
        panic!("{:?}", plan.queries[&rule.query].parameters)
    };
    assert_eq!(parameter.source, ParameterSource::Caller);
    assert!(is_row(&plan, parameter.ty));
}

fn is_row(plan: &ExecutablePlan, ty: TypeId) -> bool {
    matches!(
        plan.types[ty.0 as usize],
        TypeDef::Reference {
            kind: RefKind::RowRef { .. }
        }
    )
}

fn request_operation(plan: &mut ExecutablePlan) -> &mut Operation {
    plan.functions
        .iter_mut()
        .flat_map(|f| &mut f.body.instructions)
        .map(|i| &mut i.operation)
        .find(|o| matches!(o, Operation::Request { .. }))
        .unwrap()
}

#[test]
fn a_plan_cannot_misstate_a_request() {
    let valid = decode_executable(&accepted(REVIEWS).plan_bytes).unwrap();
    commonfabric_core_verify::verify_plan(&valid).unwrap();
    let rule = *valid
        .rules
        .keys()
        .find(|&&id| valid.reply(id).is_some())
        .unwrap();
    let issue = *valid
        .rules
        .keys()
        .find(|&&id| valid.reply(id).is_none())
        .unwrap();
    let mut plans = vec![];

    let mut plan = valid.clone();
    let Operation::Request { rule: target, .. } = request_operation(&mut plan) else {
        unreachable!()
    };
    *target = issue;
    plans.push(("a rule without a typed response", plan));

    let mut plan = valid.clone();
    let Operation::Request { arguments, .. } = request_operation(&mut plan) else {
        unreachable!()
    };
    arguments.clear();
    plans.push(("a missing row", plan));

    let mut plan = valid.clone();
    let query = plan.rules[&rule].query;
    let text = TypeId(
        plan.types
            .iter()
            .position(|t| matches!(t, TypeDef::String))
            .unwrap() as u32,
    );
    plan.queries.get_mut(&query).unwrap().parameters[0].ty = text;
    plans.push(("a prompt from the caller", plan));

    let mut plan = valid.clone();
    let reply = FieldUse {
        relation: RelationId(rule.0),
        field: ExecutablePlan::REPLY,
    };
    let mut removed = 0;
    for function in &mut plan.functions {
        removed += usize::from(function.effects.reads.fields.remove(&reply));
    }
    assert!(removed > 0);
    plans.push(("an undeclared response", plan));

    for (case, plan) in plans {
        assert!(
            commonfabric_core_verify::verify_plan(&plan).is_err(),
            "accepted {case}"
        );
    }
}

#[test]
fn a_request_outside_a_stored_list_says_what_to_write() {
    for (body, expected) in [
        (
            "if (s.on) { const reply=generateText({prompt:s.title}); return {text:reply.result ?? \"\"}; } return {text:\"\"};",
            "outside a helper, an inner loop or an if statement",
        ),
        (
            "return {text:[1,2].map(n=>generateText({prompt:`${n}`}).result ?? \"\").join(\"\")};",
            "in a map over stored rows",
        ),
        (
            "return {rows:s.reviews.map(r=>({text:r.text})).map(r=>generateText({prompt:r.text}).result ?? \"\")};",
            "in a map over stored rows",
        ),
        (
            "return {rows:s.reviews.map((r,i)=>generateText({prompt:`${i} ${r.text}`}).result ?? \"\")};",
            "does not use the index",
        ),
        (
            "const all=s.reviews.map(r=>r.text).join(); return {rows:s.reviews.map(r=>generateText({prompt:`${r.text} ${all}`}).result ?? \"\")};",
            "Write that expression in the request",
        ),
        (
            "return {rows:[...new Set(s.reviews.map(r=>r.text))].map(text=>generateText({prompt:text}).result ?? \"\")};",
            "directly over the stored list",
        ),
    ] {
        let source = format!(
            r#"import {{pattern,generateText,type PatternState}} from "@commonfabric/pattern-language";
interface State {{ title:string; on:boolean; reviews:{{text:string}}[] }}
export const Note=pattern((s:PatternState<State>)=>{{ {body} }});"#
        );
        let CompileResponse::Rejected(errors) = compile(&source) else {
            panic!("accepted {body}")
        };
        assert!(
            errors.iter().any(|e| e.message.contains(expected)),
            "{body}: {errors:?}"
        );
    }
}

/// The response of a row has that row's label, so only the listed collection
/// has to permit that rows are left out.
#[test]
fn a_list_that_may_leave_out_rows_makes_a_request_for_each_row() {
    let source = r#"import {pattern,generateText,listWithSkip,UI,type AllowListingSkip,type PatternState} from "@commonfabric/pattern-language";
interface State { reviews:AllowListingSkip<{text:string}[]> }
export const List=pattern((s:PatternState<State>)=>({[UI]:<ul>
{listWithSkip(s.reviews).map(r=><li>{generateText({prompt:r.text}).result ?? "waiting"}</li>)}
</ul>}));"#;
    let mut plan = decode_executable(&accepted(source).plan_bytes).unwrap();
    let response = RelationId(plan.rules.keys().next().unwrap().0);
    assert!(!plan.relations[&response].allow_skip);
    let skips = |query: &QueryDef| query.row_set_mode == RowSetMode::Skip;
    assert!(plan.queries.values().any(skips));
    // A list of the responses themselves still needs their own permission.
    let mut listed = plan.clone();
    let row_type = listed.relations[&response].row_type;
    let list = QueryId(listed.queries.keys().last().unwrap().0 + 1);
    let node = QueryNode {
        operator: Operator::Scan { relation: response },
        row_type,
    };
    let query = QueryDef {
        nodes: vec![node],
        output: QueryEdge {
            node: NodeId(0),
            row_type,
        },
        ..listed.queries.values().find(|q| skips(q)).unwrap().clone()
    };
    listed.queries.insert(list, query);
    let error = commonfabric_core_verify::verify_plan(&listed).unwrap_err();
    assert_eq!(
        error,
        commonfabric_core_verify::PlanRejection::QueryRowSetMode
    );
    for (&id, relation) in plan.relations.iter_mut() {
        if id != response {
            relation.allow_skip = false;
        }
    }
    assert!(commonfabric_core_verify::verify_plan(&plan).is_err());
}

#[test]
fn an_element_of_a_view_cannot_make_a_request() {
    let source = r#"import {pattern,generateText,UI,type PatternState} from "@commonfabric/pattern-language";
const Card=pattern((s:PatternState<{text:string}>)=>({[UI]:<p>{generateText({prompt:s.text}).result}</p>}));
export const List=pattern((s:PatternState<{texts:{text:string}[]}>)=>({[UI]:<div>
{s.texts.map(row=><Card text={row.text}/>)}
</div>}));"#;
    let CompileResponse::Rejected(errors) = compile(source) else {
        panic!("expected a refusal")
    };
    let [error] = errors.as_slice() else {
        panic!("{errors:?}")
    };
    assert_eq!((error.rule.as_str(), error.line), ("LANG-65", 4));
    assert!(
        error
            .message
            .contains("Make the request in the outer pattern")
    );
    // An installed pattern can make the same request.
    let (card, _) = source.split_once("export const List").unwrap();
    accepted(&card.replace("const Card", "export const Card"));
}

#[test]
fn an_answer_is_the_event_of_once() {
    let plan = decode_executable(&accepted(REVIEWS).plan_bytes).unwrap();
    assert_eq!(plan.effects.len(), 1);
    assert_eq!(plan.rules.len(), 2);
    assert_eq!(
        plan.rules
            .keys()
            .filter(|&&id| plan.reply(id).is_some())
            .count(),
        1
    );
}

#[test]
fn a_top_level_answer_is_the_event_of_once() {
    let source = r#"import {pattern,handler,once,generateText,type PatternState} from "@commonfabric/pattern-language";
interface State { title:string; summary:string }
const store=handler<{text:string},State>(({text},s)=>{s.summary=text;});
export const Note=pattern((s:PatternState<State>)=>{
 const save=store(s);
 const answer=generateText({prompt:s.title});
 const saved=once(save,answer.result?{text:answer.result}:undefined,s.title);
 return {save,summary:s.summary,waiting:saved.pending};
});"#;
    accepted(source);
}

#[test]
fn a_prompt_reads_the_fields_of_stored_rows() {
    let source = r#"import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
interface State { reviews:{text:string}[] }
export const Digest=pattern((s:PatternState<State>)=>{
 const answer=generateText({prompt:s.reviews.map(review=>review.text).join("\n")});
 return {summary:answer.result ?? "",waiting:answer.pending};
});"#;
    let plan = decode_executable(&accepted(source).plan_bytes).unwrap();
    let query = &plan.queries[&plan.rules.values().next().unwrap().query];
    assert!(query.nodes.len() > 1);
    assert!(matches!(query.nodes[0].operator, Operator::Scan { .. }));
    assert!(matches!(
        query.nodes.last().unwrap().operator,
        Operator::ApplyWithArguments { .. }
    ));
    // Any viewer's evaluation reads every review.
    assert!(
        query
            .parameters
            .iter()
            .all(|p| p.source != ParameterSource::Caller)
    );
}

#[test]
fn a_lock_keeps_the_input_of_a_response_while_the_request_is_there() {
    let source = |request: &str, output: &str| {
        format!(
            r#"import {{ fetchText, llmDialog, pattern, type PatternState }} from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{{ path: string }}>) => {{
  {request}
  return {{ path: s.path, {output} }};
}});"#
        )
    };
    let fetch = "const page = fetchText({ url: s.path });";
    let plain = source(fetch, "text: page.result");
    let dialog = source(
        r#"const chat = llmDialog({ system: "help" });"#,
        "pending: chat.pending",
    );
    let name = "response:entry#default/const:page/fetchText";
    let transcript = "response:entry#default/const:chat/llmDialog";
    // The number that a compiler gives the input of the dialog when it is free.
    let number = accepted(&dialog).updated_lock.exports.active[transcript];
    let recompile = |lock: &PlanLock, source: &str, lock_mode| {
        compile_in_process(&CompileRequest {
            lock: Some(lock.clone()),
            lock_mode,
            ..request(source)
        })
    };
    let compiled =
        |lock: &PlanLock, source: &str, lock_mode| match recompile(lock, source, lock_mode) {
            CompileResponse::Analyzed {
                executable: Some(plan),
                diagnostics,
                ..
            } if diagnostics.is_empty() => plan,
            response => panic!("{response:?}"),
        };
    let first = accepted(&plain);
    let mut stored = first.updated_lock.clone();
    assert!(!stored.exports.active.contains_key(name));
    stored.exports.active.insert(name.into(), number);

    let checked = compiled(&stored, &plain, LockMode::Check);
    assert_eq!(checked.plan_hash, first.plan_hash);
    assert_eq!(checked.updated_lock, stored);

    let waiting = source(fetch, "text: page.result, waiting: page.pending");
    let added = compiled(&stored, &waiting, LockMode::Update).updated_lock;
    assert_eq!(added.exports.active[name], number);
    assert!(added.exports.retired.is_empty());

    // An author still decides about an output of their own, and only about it.
    let renamed = source(fetch, "waiting: page.pending");
    let CompileResponse::Rejected(errors) = recompile(&stored, &renamed, LockMode::Update) else {
        panic!("a removed output needs a decision")
    };
    assert_eq!(errors[0].rule, "PLAN-11");
    assert!(!errors[0].message.contains(name), "{}", errors[0].message);

    // Beside a dialog, only the dialog has the input.
    let both = source(
        &format!(r#"{fetch} const chat = llmDialog({{ system: "help" }});"#),
        "text: page.result, pending: chat.pending",
    );
    let first = accepted(&both);
    let mut stored = first.updated_lock.clone();
    assert!(stored.exports.active.contains_key(transcript));
    stored.exports.active.insert(name.into(), 7);
    let checked = compiled(&stored, &both, LockMode::Check);
    assert_eq!(checked.plan_hash, first.plan_hash);
    assert_eq!(checked.updated_lock, stored);

    // Without the request the number retires, and no later declaration gets it.
    let without = source("", "");
    let removed = compiled(&added, &without, LockMode::Update).updated_lock;
    assert!(!removed.exports.active.contains_key(name));
    assert!(removed.exports.retired.contains(&number));
    let with_dialog = compiled(&removed, &dialog, LockMode::Update).updated_lock;
    assert_ne!(with_dialog.exports.active[transcript], number);

    // A dialog does have the input, so dropping one is a change to the lock.
    assert!(matches!(
        recompile(&with_dialog, &without, LockMode::Check),
        CompileResponse::Rejected(errors) if errors[0].rule == "PLAN-11"
    ));
}

/// A bakery whose button stores a text of the `declared` type.
fn bakery(declared: &str, prompt: &str) -> String {
    r#"import {UI,agent,handler,pattern,type CommandByAction,type Default,type PatternState,type TrustedActionWrite} from "@commonfabric/pattern-language";
interface State {
  order: DECLARED<Default<string,"">,typeof place,"Order","Bakery">;
}
const place=handler<void,State>((_,s)=>{s.order="Order bread";});
export default pattern((s: PatternState<State>)=>{
  const run=agent<{answer:string}>(s.order===""?undefined:{prompt:PROMPT});
  return {pending:run.pending,[UI]:<main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery">
    <button data-ui-action="Order" onClick={place(s)}>Order bread</button></main>};
});"#
        .replace("DECLARED", declared)
        .replace("PROMPT", prompt)
}

/// The same with the text in a row of a list.
fn bakery_with_rows(declared: &str) -> String {
    bakery(declared, "row.text")
        .replace("order: ", "orders: ")
        .replace(r#"Default<string,"">"#, "Default<Order[],[]>")
        .replace(
            "const place",
            "interface Order { text: string; urgent: boolean }\nconst place",
        )
        .replace(
            r#"s.order="Order bread""#,
            r#"s.orders.push({text:"Order bread",urgent:true})"#,
        )
        .replace(r#"s.order===""?undefined"#, "row===undefined?undefined")
        .replace("  const run", "  const row=s.orders.at(0);\n  const run")
}

/// What the compiler says about commands in a source that it accepts.
fn notices(source: &str) -> Vec<String> {
    let response = compile(source);
    let CompileResponse::Analyzed {
        diagnostics,
        executable: Some(_),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let ours = diagnostics.into_iter().filter(|d| d.rule == "LABEL-129");
    ours.map(|d| d.message).collect()
}

#[test]
fn a_prompt_says_how_its_field_declares_a_command() {
    let named = bakery("TrustedActionWrite", "command")
        .replace("  const run", "  const command=s.order;\n  const run");
    let listed = bakery("TrustedActionWrite", r#"["Use the tools.", s.order]"#);
    for (source, field) in [
        (bakery("TrustedActionWrite", "s.order"), "order"),
        (listed, "order"),
        // A constant that is another name for the field.
        (named, "order"),
        (bakery_with_rows("TrustedActionWrite"), "text"),
    ] {
        let declared = source.replace("TrustedActionWrite<", "CommandByAction<");
        assert_eq!(notices(&declared), [""; 0]);
        let [message] = &notices(&source)[..] else {
            panic!("one notice for {field}")
        };
        let hint = format!("declare `{field}` with `CommandByAction`");
        assert!(message.contains(&hint), "{message}");
    }
    // A text that the pattern puts together is no command in either case.
    let composed = bakery("TrustedActionWrite", "`Please: ${s.order}`");
    assert_eq!(notices(&composed), [""; 0]);
    // Neither is a text inside a record, which is no field of its own.
    let inside = bakery("TrustedActionWrite", "s.info.text").replace(
        "interface State {",
        "interface State { info: {text:string};",
    );
    assert_eq!(notices(&inside), [""; 0]);
}

#[test]
fn a_plan_names_the_text_fields_in_which_a_press_gives_a_command() {
    let commands = |source: &str| {
        let compiled = accepted(source);
        let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
        let name = |column: &FieldUse| {
            let fields = &compiled.updated_lock.fields[&column.relation.0].active;
            let mut names = fields.iter().filter(|(_, id)| **id == column.field.0);
            names.next().unwrap().0.clone()
        };
        let mut found = Vec::new();
        for (control, columns) in &plan.interface.commands {
            let names = (control.action.clone(), control.surface.clone());
            assert_eq!(names, ("Order".into(), "Bakery".into()));
            found.extend(columns.iter().map(name));
        }
        found
    };
    assert_eq!(commands(&bakery("CommandByAction", "s.order")), ["order"]);
    assert_eq!(commands(&bakery_with_rows("CommandByAction")), ["text"]);
    let none = commands(&bakery("TrustedActionWrite", "s.order"));
    assert_eq!(none, [""; 0]);
    // The author can require more evidence of the page.
    let more = bakery("CommandByAction", "s.order")
        .replace(r#""Bakery">;"#, r#""Bakery",["Bakery","Reviewed"]>;"#)
        .replace(r#"integrity="Bakery""#, r#"integrity="Bakery Reviewed""#);
    assert_eq!(commands(&more), ["order"]);
}

/// A stored value has one label, so a text inside it has no claim of its own.
#[test]
fn a_command_needs_a_field_that_is_a_text() {
    for (ty, value) in [
        ("Default<string[],[]>", r#"["Order bread"]"#),
        ("{text:string}|undefined", r#"{text:"Order bread"}"#),
        ("Default<{urgent:boolean}[],[]>", "ROWS"),
    ] {
        let source = bakery("CommandByAction", r#""Bake.""#)
            .replace(r#"Default<string,"">"#, ty)
            .replace(r#"s.order="Order bread""#, &format!("s.order={value}"))
            .replace("s.order=ROWS", "s.order.push({urgent:true})")
            .replace(r#"s.order===""?undefined:"#, "");
        let CompileResponse::Rejected(errors) = compile(&source) else {
            panic!("{ty} is no text")
        };
        let message = &errors[0].message;
        assert!(message.contains("`CommandByAction` on"), "{message}");
    }
}

/// A name that the pattern computes identifies no control.
#[test]
fn a_declared_control_has_a_fixed_name() {
    let source = bakery("CommandByAction", "s.order");
    for (name, value) in [("data-ui-action", "Order"), ("data-ui-pattern", "Bakery")] {
        let fixed = format!(r#"{name}="{value}""#);
        let response = compile(&source.replace(&fixed, &format!("{name}={{s.order}}")));
        let CompileResponse::Rejected(errors) = &response else {
            panic!("{name}: {response:?}")
        };
        let hint = format!("write `{name}` as a quoted text");
        assert!(errors[0].message.contains(&hint), "{errors:?}");
    }
    let response = compile(&source.replace(r#"action="Order""#, r#"action="Orders""#));
    let CompileResponse::Rejected(errors) = &response else {
        panic!("{response:?}")
    };
    assert_eq!(errors[0].rule, "LANG-122");
    assert_eq!(errors[0].file, "main.tsx");
    assert_eq!((errors[0].line, errors[0].column), (9, 5));
    let hint = "declares the control `Orders` on `Bakery`. The declared control is `Order` on";
    assert!(errors[0].message.contains(hint), "{errors:?}");
}

/// A disclosure covers only the value it names.
#[test]
fn the_whole_text_requires_every_shown_value() {
    let source = bakery("CommandByAction", "s.order")
        .replace(
            "interface State {",
            r#"interface State { kind: Default<string,"rye">; count: Default<string,"two">;"#,
        )
        .replace("onClick=", "discloses={[s.kind]} onClick=")
        .replace(">Order bread<", ">Order {s.count} {s.kind}<");
    let warnings = notices(&source);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("List it, and"), "{warnings:?}");
    let all = source.replace("[s.kind]", "[s.kind, s.count]");
    assert!(notices(&all).is_empty());
}

/// Words beside a value that the control does not disclose are not all that the
/// person saw. The name of the action counts only for a control without words.
#[test]
fn a_command_of_a_control_is_all_that_it_shows() {
    let rye = "rye".to_owned();
    for (control, undisclosed, disclosed) in [
        ("Take bread", Some("Take bread"), Some("Take bread")),
        (
            "Take <b>rye</b> bread",
            Some("Take rye bread"),
            Some("Take rye bread"),
        ),
        ("{s.kind}", Some("Order"), Some("Order")),
        ("Keep {s.kind}", None, Some("Keep rye")),
        ("Take no {s.kind} <b>now</b>", None, Some("Take no rye now")),
        (
            "Take <cf-text tone=\"muted\">rye</cf-text>",
            Some("Take rye"),
            Some("Take rye"),
        ),
        ("Take <b slot=\"none\">no</b> bread", None, None),
        ("Take <cf-chip label=\"rye\" />", None, None),
        ("<cf-chip label=\"rye\" />", Some("Order"), Some("Order")),
        ("", Some("Order"), Some("Order")),
    ] {
        let source = r#"import {UI,handler,pattern,type CommandByAction,type Default,type PatternState} from "@commonfabric/pattern-language";
interface State {
  order: CommandByAction<Default<string,"">,typeof place,"Order","Bakery">;
  kind: Default<string,"rye">;
}
const place=handler<void,State>((_,s)=>{s.order="Order bread";});
export default pattern((s: PatternState<State>)=>({
  [UI]:<main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery">
    <button data-ui-action="Order" onClick={place(s)}>CONTROL</button></main>
}));"#;
        let source = source.replace("CONTROL", control);
        let compiled = accepted(&source);
        let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
        let template = plan.templates.values().next().unwrap();
        let (&node, _) = template.reviewed_sites().iter().next().unwrap();
        let notices = notices(&source);
        match (undisclosed, disclosed) {
            (Some(_), _) => assert_eq!(notices, [""; 0], "{control}"),
            (None, Some(_)) => assert!(notices[0].contains("List it, and"), "{notices:?}"),
            (None, None) => assert!(notices[0].contains("words of its own"), "{notices:?}"),
        }
        for (value, words) in [(None, undisclosed), (Some(&rye), disclosed)] {
            let shown = template.reviewed_words(node, &plan.constants, &|_| value.cloned());
            assert_eq!(shown.as_deref(), words, "{control}");
        }
    }
}

/// The author names who may read an answer by inputs that are people.
#[test]
fn a_ceiling_names_the_people_of_principal_inputs() {
    let source = |options: &str| {
        bakery("TrustedActionWrite", &format!("s.order{options}"))
            .replace("import {", "import {type Principal,")
            .replace("interface State {", "interface State { owner: Principal;")
    };
    let policies = |options: &str| {
        let compiled = accepted(&source(options));
        let plan = decode_plan(&compiled.with_debug()).unwrap().executable;
        plan.policies.len()
    };
    assert!(policies(",ceiling:[s.owner]") > policies(""));

    let array = "Use an array of principal inputs for the response ceiling";
    let input = "Expected a principal input";
    for (ceiling, expected) in [
        ("s.owner", array),
        ("[s.order]", input),
        (r#"["ada"]"#, input),
    ] {
        let response = compile(&source(&format!(",ceiling:{ceiling}")));
        let CompileResponse::Rejected(errors) = &response else {
            panic!("{ceiling}: {response:?}")
        };
        assert_eq!(errors[0].message, expected, "{ceiling}");
    }
}
