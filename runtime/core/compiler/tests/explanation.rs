//! Source witnesses are independent of emission and the verifier's bounds.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, Severity, SubprocessCompiler, check_types,
    compile_in_process, explain_flows,
    explanation::{Exit, Input, Outcome, Report, SourceRange},
    flow::Decision,
};

#[path = "explanation/aliases.rs"]
mod aliases;

fn request(body: &str) -> CompileRequest {
    let source = r#"import {handler,pattern,type PatternState,type Confidential,type MaxConfidentiality} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State={secret:Confidential<number,Team>;visible:number;gate:boolean;variable:MaxConfidentiality<number,Team>};
function lookup(s:State):number{return s.secret;}
function read(s:State):number{return lookup(s);}
function take<T>(x:T):T{return x;}
const copy=handler<{flag:boolean},State>((event,s)=>{BODY});
export const App=pattern((s:PatternState<State>)=>({copy:copy(s)}));"#;
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.replace("BODY", body))].into(),
        limits: Default::default(),
        edits: Default::default(),
        lock: None,
        lock_mode: LockMode::Init,
    }
}

fn text<'a>(req: &'a CompileRequest, at: &SourceRange) -> &'a str {
    &req.modules[&at.file][at.start as usize..at.end as usize]
}

fn report(body: &str) -> Report {
    explain_flows(&request(body))
        .unwrap()
        .remove(0)
        .body
        .unwrap()
}

#[test]
fn the_guarded_read_has_two_reaching_paths_and_an_early_return() {
    let req = request("/* 🍩 */ if(s.gate){if(read(s)>0){return;}} s.visible=1;");
    let checked = check_types(&req);
    let compiled = compile_in_process(&req);
    let handlers = explain_flows(&req).unwrap();
    let r = handlers[0].body.as_ref().unwrap();
    let w = &r.writes[0];
    assert_eq!(text(&req, &w.at), "s.visible=1");
    assert_eq!(w.outcome, Outcome::Mixed);
    assert_eq!(w.paths.len(), 2);
    let denied = &w.paths[0];
    assert_eq!(denied.decision, Decision::Refused);
    assert!(denied.value.is_empty());
    assert_eq!(denied.control, [0, 1]);
    let secret = &r.reads[1];
    assert_eq!(secret.input, Input::State("secret".into()));
    assert_eq!(text(&req, &secret.origin.at), "s.secret");
    assert_eq!(
        secret
            .origin
            .calls
            .iter()
            .map(|&id| text(&req, &r.calls[id].at))
            .collect::<Vec<_>>(),
        ["read(s)", "lookup(s)"]
    );
    assert_eq!(w.paths[1].decision, Decision::Allowed);
    assert_eq!(w.paths[1].observed, [0]);
    assert_eq!(r.completions.len(), 3);
    assert!(
        r.completions
            .iter()
            .any(|end| matches!(end.exit, Exit::Return(_)) && end.staged.is_empty())
    );
    assert_eq!(handlers, explain_flows(&req).unwrap());
    let notices = &handlers[0].diagnostics;
    assert_eq!(notices.len(), 1);
    let d = &notices[0];
    assert_eq!(d.severity, Severity::Notice);
    assert_eq!(d.rule, "D18");
    let prefix = req.modules["main.tsx"]
        .lines()
        .nth(6)
        .unwrap()
        .split_once("s.visible")
        .unwrap()
        .0;
    assert_eq!(
        (d.file.as_str(), d.line, d.column),
        ("main.tsx", 7, prefix.encode_utf16().count() + 1)
    );
    for part in [
        "some paths",
        "true",
        "false",
        "secret",
        "alice",
        "main.tsx:4:",
        "via main.tsx:7:",
        "main.tsx:5:",
        "same readers",
    ] {
        assert!(d.message.contains(part), "{d:?}");
    }
    assert!(
        matches!(&checked, CompileResponse::Analyzed { diagnostics, executable: None, .. } if diagnostics == notices)
    );
    let CompileResponse::Analyzed {
        diagnostics,
        executable: Some(plan),
        ..
    } = &compiled
    else {
        panic!("expected a verified plan, got {compiled:?}");
    };
    assert_eq!(diagnostics, notices);
    assert_eq!(&plan.diagnostics, notices);
    assert_eq!(plan.flows[0].decision, Decision::DecidedAtRunTime);
    assert!(plan.flows[0].branch.iter().any(|i| i.read == "secret"));
    let debug = commonfabric_core_ir::plan::decode_plan(&plan.with_debug())
        .unwrap()
        .debug
        .unwrap();
    assert!(debug.diagnostics[0].message.contains(&d.message));
    let worker = SubprocessCompiler::new(env!("CARGO_BIN_EXE_commonfabric-compiler"));
    let timeout = std::time::Duration::from_secs(10);
    assert_eq!(
        worker.check_types(&req, timeout, 256 << 20).unwrap(),
        checked
    );
    assert_eq!(
        worker.compile_isolated(&req, timeout, 256 << 20).unwrap(),
        compiled
    );
}

#[test]
fn a_linked_write_keeps_the_parents_influences_on_the_reaching_path() {
    let mut req = request("");
    let source = r#"import {UI,pattern,handler,type PatternState,type Default,type Confidential} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type State={secret:Confidential<number,Team>;visible:Default<number,0>;gate:boolean};
const copy=handler<void,State>((_,s)=>{if(s.gate){if(s.secret>0)return;}s.visible=1;});
export const Button=pattern((s:PatternState<State>)=>({[UI]:<button onClick={copy(s)}>Save</button>}));
export const App=pattern((s:PatternState<State>)=>({[UI]:<Button gate={s.gate} visible={s.visible} secret={s.secret}/>}));"#;
    req.modules.insert(req.entry.clone(), source.into());
    let CompileResponse::Analyzed {
        executable: Some(plan),
        diagnostics,
        ..
    } = compile_in_process(&req)
    else {
        panic!("the child can write when the public guard is false");
    };
    // The write can be refused, and the browser cannot predict the event.
    let mut rules = diagnostics.iter().map(|d| &d.rule[..]).collect::<Vec<_>>();
    rules.sort();
    assert_eq!(rules, ["CLIENT-50", "D18"]);
    assert!(plan.diagnostics.is_empty());
    for notice in &diagnostics {
        assert_eq!(notice.severity, Severity::Notice);
        assert!(plan.links[0].diagnostics.contains(notice));
    }
    assert_eq!(plan.links[0].flows[0].decision, Decision::DecidedAtRunTime);

    let private = source.replace("export const App=pattern((s:PatternState<State>",
        "type Parent={secret:Confidential<number,Team>;visible:Default<number,0>;gate:Confidential<boolean,Team>};
         export const App=pattern((s:PatternState<Parent>");
    req.modules.insert(req.entry.clone(), private);
    let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
        panic!("the parent supplied a confidential guard");
    };
    assert_eq!(errors[0].rule, "D18");
    assert_eq!(errors[0].severity, Severity::Error);
    assert!(errors[0].message.contains("gate"), "{errors:?}");

    // The child's skipped secret and its required guard both come from
    // one parent field. The guard still brings that field to the write.
    let shared = source
        .replace("Confidential<number", "Confidential<boolean")
        .replace("s.secret>0", "s.secret")
        .replace("gate={s.gate}", "gate={s.secret}");
    req.modules.insert(req.entry.clone(), shared);
    assert!(matches!(
        check_types(&req),
        CompileResponse::Analyzed { .. }
    ));
    let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
        panic!("both child inputs inherit the same confidential read");
    };
    assert_eq!(errors[0].rule, "D18", "{errors:?}");
    assert!(errors[0].message.contains("secret"), "{errors:?}");
}

#[test]
fn a_returning_arm_cannot_taint_the_only_path_that_reaches_the_write() {
    let req = request("if(s.gate){const n=read(s);return;} s.visible=1;");
    assert!(matches!(check_types(&req), CompileResponse::Analyzed {
        executable: None, diagnostics, ..
    } if diagnostics.is_empty()));
    let CompileResponse::Analyzed {
        executable: Some(plan),
        diagnostics,
        ..
    } = compile_in_process(&req)
    else {
        panic!("the assignment runs only on the public path");
    };
    assert!(diagnostics.is_empty());
    assert_eq!(plan.flows[0].decision, Decision::DecidedAtRunTime);
}

#[test]
fn type_checking_reports_each_definite_refusal_in_source_order() {
    let req = request("if(s.gate){s.visible=read(s); s.visible=1;}");
    for response in [check_types(&req), compile_in_process(&req)] {
        let CompileResponse::Rejected(errors) = response else {
            panic!("missing D18")
        };
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].column < errors[1].column);
        for error in errors {
            assert_eq!(error.severity, Severity::Error);
            assert_eq!(error.rule, "D18");
            assert!(error.message.contains("secret"), "{error:?}");
        }
    }
}

#[test]
fn an_expression_with_two_known_outcomes_gets_a_notice() {
    let req = request("s.visible=s.gate ? s.secret : 1;");
    for response in [check_types(&req), compile_in_process(&req)] {
        assert!(
            matches!(&response, CompileResponse::Analyzed { diagnostics, .. }
            if diagnostics.len() == 1 && diagnostics[0].severity == Severity::Notice),
            "{response:?}"
        );
    }
}

#[test]
fn handlers_that_share_a_callback_get_one_notice() {
    let mut req = request("s.visible=s.gate ? s.secret : 1;");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source
        .replace(
            "const copy=handler<{flag:boolean},State>((event,s)=>{",
            "function run(event:{flag:boolean},s:State){",
        )
        .replace(
            "});\nexport",
            "}\nconst copy=handler<{flag:boolean},State>(run);\nconst again=handler<{flag:boolean},State>(run);\nexport",
        )
        .replace("({copy:copy(s)})", "({copy:copy(s),again:again(s)})");
    // A build refuses a callback that is not written in place.
    let CompileResponse::Analyzed { diagnostics, .. } = check_types(&req) else {
        panic!("expected a successful check");
    };
    let rules = diagnostics.iter().map(|d| &d.rule[..]).collect::<Vec<_>>();
    assert_eq!(rules, ["D18"]);
}

#[test]
fn completed_batches_include_late_reads_and_abandoned_writes() {
    let r = report(
        "s.visible=1; if(s.gate){if(read(s)>0){throw new Error('stop');}return;} s.visible=2;",
    );
    let w = &r.writes[0];
    assert_eq!(w.outcome, Outcome::Allowed);
    assert!(w.paths[0].observed.is_empty());
    assert_eq!(w.paths[0].completions, [0, 1, 2]);
    assert_eq!(r.completions[0].observed, [0, 1]);
    assert!(matches!(r.completions[0].exit, Exit::Fault(_)));
    assert!(r.completions[0].admission.is_empty());
    assert!(matches!(r.completions[1].exit, Exit::Return(_)));
    assert_eq!(r.completions[1].staged, [0]);
    assert_eq!(r.completions[1].admission[&0], Decision::Refused);
    assert_eq!(r.completions[2].staged, [0, 1]);
    assert_eq!(r.completions[2].admission[&0], Decision::Allowed);
    assert_eq!(r.writes[1].paths[0].completions, [2]);
}

fn one_notice(req: &CompileRequest) -> String {
    let CompileResponse::Analyzed {
        diagnostics: checked,
        ..
    } = check_types(req)
    else {
        panic!("expected a successful check");
    };
    let compiled = compile_in_process(req);
    let CompileResponse::Analyzed {
        executable: Some(plan),
        diagnostics,
        ..
    } = compiled
    else {
        panic!("{compiled:?}");
    };
    assert_eq!(diagnostics, checked);
    assert_eq!(plan.diagnostics, checked);
    assert_eq!(checked.len(), 1, "{checked:?}");
    assert_eq!(checked[0].rule, "D18");
    assert_eq!(checked[0].severity, Severity::Notice);
    assert_eq!(plan.flows.len(), 1);
    assert_eq!(plan.flows[0].decision, Decision::DecidedAtRunTime);
    checked.into_iter().next().unwrap().message
}

#[test]
fn a_later_confidential_read_explains_which_completion_refuses_a_write() {
    let req = request("s.visible=1; if(s.gate){if(read(s)>0)return;}");
    let message = one_notice(&req);
    assert!(
        message.contains("later branch observation reads secret"),
        "{message}"
    );
    assert!(
        message.contains("true at") && message.contains("via"),
        "{message}"
    );

    let req = request("s.visible=1; if(s.gate){const n=read(s);throw new Error('stop');}");
    let CompileResponse::Analyzed {
        executable: Some(plan),
        diagnostics,
        ..
    } = compile_in_process(&req)
    else {
        panic!("a fault discards the staged write");
    };
    assert!(diagnostics.is_empty());
    assert_eq!(plan.flows[0].decision, Decision::Allowed);
}

#[test]
fn a_live_guard_does_not_make_a_conditional_refusal_unconditional() {
    let req = request("if(event.flag){if(read(s)>0)return;} s.visible=1;");
    assert!(one_notice(&req).contains("refused on some paths"));
    let req = request("if(event.flag){return;} s.visible=read(s);");
    for response in [check_types(&req), compile_in_process(&req)] {
        assert!(matches!(response, CompileResponse::Rejected(ds)
            if ds[0].rule == "D18" && ds[0].severity == Severity::Error));
    }
}

#[test]
fn helper_writes_keep_their_enclosing_calls_and_argument_policies() {
    let request = |body: &str| {
        let mut req = request(body);
        let source = req.modules.get_mut("main.tsx").unwrap();
        *source = source.replace(
            "const copy=",
            "
            function save(x:State,v:number):void{x.visible=v;}
            function forward(x:State,v:number):void{save(x,v);}
            const copy=",
        );
        req
    };
    let req = request("if(s.gate){if(read(s)>0)return;} forward(s,1);");
    let message = one_notice(&req);
    assert!(message.matches(" via ").count() >= 2, "{message}");
    let req = request("if(s.gate){forward(s,read(s));}else{forward(s,1);}");
    for response in [check_types(&req), compile_in_process(&req)] {
        assert!(matches!(response, CompileResponse::Rejected(ds)
            if ds[0].rule == "D18" && ds[0].severity == Severity::Error));
    }
}

#[test]
fn a_known_nullish_operand_selects_only_the_reachable_default() {
    for (left, expected) in [
        ("null", Outcome::Refused),
        ("undefined", Outcome::Refused),
        ("'x'", Outcome::Allowed),
        ("''", Outcome::Allowed),
        ("false", Outcome::Allowed),
        ("0", Outcome::Allowed),
    ] {
        let r = report(&format!("const v={left} ?? s.secret; s.visible=1;"));
        assert_eq!(r.writes[0].outcome, expected, "{left}");
        assert_eq!(r.writes[0].paths.len(), 1);
    }
}

#[test]
fn helpers_compare_each_actual_with_null_and_undefined() {
    let r = report(
        "const missing=(x:number|undefined)=>x===undefined;
         const present=(x:string|undefined)=>undefined!==x;
         const isNull=(x:number|null)=>null===x;
         if(missing(0)){s.visible=s.secret;}
         if(isNull(1)){s.visible=s.secret;}
         if(present('')){s.visible=1;}
         if(missing(undefined)){s.visible=s.secret;}",
    );
    assert_eq!(r.writes[0].outcome, Outcome::Unreachable);
    assert_eq!(r.writes[1].outcome, Outcome::Unreachable);
    assert_eq!(r.writes[2].outcome, Outcome::Allowed);
    assert_eq!(r.writes[3].outcome, Outcome::Refused);
    assert_eq!(r.completions.len(), 1);
}

#[test]
fn text_and_bytes_use_declared_scalar_policies() {
    let mut req = request("s.title='ok';s.picture=s.source;");
    let src = req.modules.get_mut("main.tsx").unwrap();
    *src = src
        .replace("type PatternState", "type Text,type PatternState")
        .replace(
            "type State={",
            "type State={title:Text;picture:Bytes;source:Confidential<Bytes,Team>;",
        );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.writes[0].outcome, Outcome::Allowed);
    assert_eq!(r.writes[1].outcome, Outcome::Refused);
    assert!(r.runtime_reads.is_empty());
}

#[test]
fn known_refusals_and_live_inputs_are_separate_on_each_path() {
    use Outcome::*;
    for (body, outcome) in [
        ("if(s.gate){const x=read(s);return;} s.visible=1;", Allowed),
        ("if(read(s)>0){} s.visible=1;", Refused),
        (
            "if(s.gate){if(read(s)>0){return;}} s.visible=s.secret;",
            Refused,
        ),
        ("if(event.flag){return;} s.visible=1;", Runtime),
        ("if(event.flag){return;} s.visible=s.secret;", Refused),
        ("s.visible=s.variable;", Runtime),
        ("s.variable=read(s);", Allowed),
        ("s.visible=s.gate ? s.secret : 0;", Mixed),
        ("s.visible=s.gate ? s.secret : s.variable;", Runtime),
        ("return; s.visible=s.secret;", Unreachable),
        ("return; if(s.gate){s.visible=s.secret;}", Unreachable),
        ("while(false){s.visible=s.secret;}", Unreachable),
    ] {
        assert_eq!(report(body).writes[0].outcome, outcome, "{body}");
    }
}

#[test]
fn calls_use_their_own_arguments_and_alias_writes_invalidate_guards() {
    let r = report("s.visible=take(s.visible);s.visible=take(s.secret);");
    assert_eq!(r.writes[0].outcome, Outcome::Allowed);
    assert_eq!(r.writes[1].outcome, Outcome::Refused);
    assert_eq!(r.writes[0].paths[0].value, [0]);
    assert_eq!(r.writes[1].paths[0].value, [1]);
    assert_eq!(r.calls[0].definition, r.calls[1].definition);
    assert_ne!(r.calls[0].at, r.calls[1].at);
    for (field, expected) in [
        ("gate=false", Outcome::Mixed),
        ("variable=1", Outcome::Allowed),
    ] {
        let r = report(&format!(
            "const alias=s; if(s.gate){{if(read(s)>0){{return;}} alias.{field};}} if(s.gate){{return;}} s.visible=1;"
        ));
        assert_eq!(r.writes[1].outcome, expected);
    }
}

#[test]
fn an_unsupported_sibling_can_leave_a_checked_body_to_explain() {
    let mut req = request("let count=0;const all=[count++];");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source=source.replace("export const App","const save=handler<void,State>((_,s)=>{s.visible=s.gate?s.secret:1;});export const App")
        .replace("copy:copy(s)","copy:copy(s),save:save(s)");
    assert!(matches!(
        check_types(&req),
        CompileResponse::Analyzed { diagnostics, .. } if diagnostics.len() == 1 && diagnostics[0].severity == Severity::Notice
    ));
    assert!(
        matches!(compile_in_process(&req),CompileResponse::Rejected(errors) if errors.len() == 2 && errors[0].rule=="PLAN-61" && errors[1].severity == Severity::Notice)
    );
    let handlers = explain_flows(&req).unwrap();
    assert!(handlers[0].body.is_err());
    assert_eq!(
        handlers[1].body.as_ref().unwrap().writes[0].outcome,
        Outcome::Mixed
    );
    assert!(explain_flows(&request("s.visible='wrong';")).is_err());
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("s.gate?s.secret:1", "read(s)");
    assert!(
        matches!(check_types(&req), CompileResponse::Rejected(errors) if errors[0].rule=="D18")
    );
    assert!(
        matches!(compile_in_process(&req), CompileResponse::Rejected(errors) if errors.len() == 2 && errors[0].rule=="PLAN-61" && errors[1].rule=="D18")
    );
}

#[test]
fn a_precision_limit_discards_partial_reports_and_a_hard_limit_rejects() {
    let mut req = request(&format!(
        "s.visible=1; {} s.visible=2;",
        "if(event.flag){} ".repeat(6)
    ));
    let err = explain_flows(&req).unwrap().remove(0).body.unwrap_err();
    assert_eq!(err.reason, "alternative limit");
    let mut low = 0;
    let mut high = req.limits.work_budget;
    while low + 1 < high {
        req.limits.work_budget = (high + low) / 2;
        if matches!(check_types(&req), CompileResponse::Analyzed { .. }) {
            high = req.limits.work_budget;
        } else {
            low = req.limits.work_budget;
        }
    }
    req.limits.work_budget = high;
    assert!(matches!(
        check_types(&req),
        CompileResponse::Analyzed { .. }
    ));
    assert!(explain_flows(&req).unwrap()[0].body.is_err());
    req.limits.work_budget = low;
    let errors = explain_flows(&req).unwrap_err();
    assert_eq!(errors[0].rule, "D16");
    assert_eq!(check_types(&req), CompileResponse::Rejected(errors));
    assert!(
        matches!(compile_in_process(&req), CompileResponse::Rejected(errors) if errors.len() == 1 && errors[0].rule=="D16")
    );
}

#[test]
fn each_invocation_binds_captures_and_mutable_actuals_before_returning() {
    let r = report(
        "const xs:number[]=[]; const box={xs}; const alias=box.xs;
        const append=(v:number)=>{alias.push(v);};
        append(s.visible); s.visible=box.xs.length; append(s.secret); s.visible=xs.length;",
    );
    assert_eq!(r.calls[0].summary, r.calls[1].summary);
    assert_eq!(r.mutations.len(), 2);
    assert!(
        r.mutations
            .iter()
            .all(|m| !m.escapes && m.affected.len() == 2)
    );
    assert_eq!(r.mutations[1].origin.calls, [1]);
    assert_eq!(r.writes[0].paths[0].value, [0]);
    assert_eq!(r.writes[1].paths[0].value, [0, 1]);
    assert_eq!(r.writes[0].outcome, Outcome::Allowed);
    assert_eq!(r.writes[1].outcome, Outcome::Refused);
}

#[test]
fn helper_control_and_faults_survive_a_discarded_result() {
    let r=report("const check=(x:State):number=>{if(x.gate){if(x.secret>0)throw new Error('stop'); return 0;} return 1;};
        check(s); s.visible=1;");
    assert_eq!(r.completions.len(), 3);
    assert!(matches!(r.completions[0].exit, Exit::Fault(_)));
    assert_eq!(r.writes[0].outcome, Outcome::Mixed);
    assert_eq!(r.writes[0].paths.len(), 2);
    assert_eq!(r.writes[0].paths[0].control, [0, 1]);
    assert_eq!(r.writes[0].paths[1].control, [0]);
}

#[test]
fn assignments_in_separate_arms_and_short_circuits_keep_their_own_values() {
    let r = report("let n=s.visible; if(s.gate){n=s.secret;} s.visible=n;");
    assert_eq!(r.writes[0].paths[0].value, [2]);
    assert_eq!(r.writes[0].paths[1].value, [0]);
    assert_eq!(r.writes[0].outcome, Outcome::Mixed);
    for test in ["s.gate && s.secret>0", "s.gate || s.secret>0"] {
        let r = report(&format!("const b={test}; s.visible=1;"));
        assert_eq!(r.writes[0].outcome, Outcome::Mixed);
        assert_eq!(r.writes[0].paths.len(), 2);
    }
}

#[test]
fn a_reference_selection_is_distinct_from_the_constant_written() {
    let mut req = request("const row=s.items.at(s.secret); if(row!==undefined){row.key=1;}");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "type State={",
        "type Item={key:number}; type State={items:Item[];",
    );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    let write = &r.writes[0];
    assert!(write.indirect && write.runtime_ceiling && r.mutations[0].escapes);
    assert_eq!(write.outcome, Outcome::Runtime);
    assert_eq!(write.field, "key");
    let witness = &write.paths[0];
    assert!(witness.value.is_empty());
    assert!(
        witness
            .destination
            .iter()
            .any(|&i| r.reads[i].input == Input::State("secret".into()))
    );
    assert_eq!(text(&req, &write.at), "row.key=1");
}

#[test]
fn bounded_loops_route_continue_and_break_and_discard_incomplete_paths() {
    let r = report(
        "let n=0; for(let i=0;i<3;i++){if(i===0){continue;} n=s.secret; break;} s.visible=n;",
    );
    assert_eq!(r.writes[0].outcome, Outcome::Refused);
    assert_eq!(r.writes[0].paths.len(), 1);
    let r =
        report("for(const n of [1,2]){if(s.gate){break;}const x=s.secret;continue;} s.visible=1;");
    assert_eq!(r.writes[0].outcome, Outcome::Mixed);
}

#[test]
fn a_loop_of_unknown_length_may_run_no_pass() {
    for (body, outcome) in [
        ("while(s.gate){if(s.secret>0){break;}}", Outcome::Mixed),
        ("while(s.gate){if(s.secret>0){continue;}}", Outcome::Mixed),
        (
            "for(let i=0;i<s.variable;i++){const x=s.secret;}",
            Outcome::Runtime,
        ),
        (
            "for(const n of s.items){if(s.secret>n){break;}}",
            Outcome::Runtime,
        ),
        // The first pass or the first test always runs.
        ("do{if(s.secret>0){break;}}while(s.gate);", Outcome::Refused),
        ("do{}while(s.secret>0);", Outcome::Refused),
        ("while(s.secret>0){}", Outcome::Refused),
        ("for(;;){if(s.secret>0){break;}}", Outcome::Refused),
        ("while(true){if(s.secret>0){break;}}", Outcome::Refused),
        (
            "for(const n of [1,2]){if(s.secret>n){break;}}",
            Outcome::Refused,
        ),
        // The number of passes is known, but too large to follow each one.
        (
            "for(let i=0;i<99;i++){if(s.secret>i){break;}}",
            Outcome::Refused,
        ),
        (
            "for(const n of [1,2,3,4,5,6,7,8,9,10]){if(s.secret>n){break;}}",
            Outcome::Refused,
        ),
    ] {
        let mut req = request(&format!("{body} s.visible=1;"));
        let source = req.modules.get_mut("main.tsx").unwrap();
        *source = source.replace("type State={", "type State={items:number[];");
        let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
        assert_eq!(r.writes[0].outcome, outcome, "{body}");
        // A site is an error only if every path to it is refused.
        let refused = matches!(compile_in_process(&req), CompileResponse::Rejected(_));
        assert_eq!(refused, outcome == Outcome::Refused, "{body}");
    }
}

/// The result of a function that returns from a loop has the reads of its path.
#[test]
fn a_function_returns_from_a_loop() {
    for (body, outcome) in [
        (
            "for(const n of [1,2]){return n;} return 1;",
            Outcome::Allowed,
        ),
        (
            "for(const n of [1,2]){if(s.gate){return s.secret;}} return 1;",
            Outcome::Mixed,
        ),
        (
            "for(const n of [1,2]){for(const m of [n]){if(s.gate){return s.secret;}}} return 1;",
            Outcome::Mixed,
        ),
        (
            "for(const n of s.items){if(n>1){return s.secret;}} return 1;",
            Outcome::Runtime,
        ),
        (
            "for(const n of [1,2]){return s.secret;} return 1;",
            Outcome::Refused,
        ),
        (
            "for(const n of [1,2]){if(s.secret>n){return n;}} return 1;",
            Outcome::Refused,
        ),
        (
            "while(true){if(s.gate){return s.secret;} return 1;} return 1;",
            Outcome::Mixed,
        ),
        ("for(;;){if(s.gate){return 1;}} return 1;", Outcome::Runtime),
    ] {
        let mut req = request("s.visible=pick(s);");
        let source = req.modules.get_mut("main.tsx").unwrap();
        *source = source.replace("type State={", "type State={items:number[];");
        *source = source.replace(
            "const copy=",
            &format!("function pick(s:State):number{{{body}}} const copy="),
        );
        let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
        assert_eq!(r.writes[0].outcome, outcome, "{body}");
        let refused = matches!(compile_in_process(&req), CompileResponse::Rejected(_));
        assert_eq!(refused, outcome == Outcome::Refused, "{body}");
    }
}

/// One pass stands for all the later ones, so it can prove a refusal but not
/// that a write is allowed.
#[test]
fn a_later_pass_can_have_the_reads_of_every_pass_before_it() {
    for (body, compiles) in [
        ("let n=0; while(s.gate){s.visible=n; n=s.secret;}", true),
        (
            "let n=0; let i=0; while(s.gate){i++; if(i===12){n=s.secret;} s.visible=n;}",
            true,
        ),
        (
            "let n=0; for(let i=0;i<99;i++){if(i===50){n=s.secret;} s.visible=n;}",
            true,
        ),
        (
            "let first=true; while(s.gate){if(first){first=false;}else{s.visible=1;} const x=s.secret;}",
            true,
        ),
    ] {
        let r = report(body);
        let writes = &r.writes;
        assert!(
            writes
                .iter()
                .flat_map(|w| &w.paths)
                .any(|path| path.decision != Decision::Allowed),
            "{body} {writes:?}"
        );
        let CompileResponse::Analyzed { executable, .. } = compile_in_process(&request(body))
        else {
            assert!(!compiles, "{body}");
            continue;
        };
        assert!(compiles, "{body}");
        let flows = executable.unwrap().flows;
        let write = flows.iter().find(|f| f.sink == "write to visible");
        let decision = &write.unwrap().decision;
        assert_eq!(*decision, Decision::DecidedAtRunTime, "{body}");
    }
}

/// The diagnostic names a read once, whatever the number of its passes.
#[test]
fn a_read_in_a_loop_appears_once_in_a_diagnostic() {
    let req = request("for(const n of [1,2,3]){const x=s.secret;} s.visible=1;");
    let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
        panic!("expected a refusal")
    };
    assert_eq!(
        errors[0].message.matches("secret at").count(),
        1,
        "{errors:?}"
    );
}

#[test]
fn checked_integer_arithmetic_has_a_possible_fault_completion() {
    for (op, expected) in [
        ("s.left/s.right", vec![0, 1]),
        ("-s.left", vec![0]),
        ("s.left**s.right", vec![0, 1]),
    ] {
        let mut req = request(&format!("s.visible=1; const n={op}; s.visible=2;"));
        let source = req.modules.get_mut("main.tsx").unwrap();
        *source = source.replace("type State={", "type State={left:bigint;right:bigint;");
        let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
        assert_eq!(r.writes[0].paths[0].completions, [0, 1]);
        assert_eq!(r.completions[0].staged, [0]);
        assert!(matches!(r.completions[0].exit, Exit::Fault(_)));
        assert_eq!(r.writes[1].paths[0].control, expected);
    }
}

#[test]
fn reexports_keep_the_helper_definition_separate_from_the_call() {
    let mut req = request("s.visible=fetchValue(s);");
    req.modules.insert(
        "read.ts".into(),
        "export function pick(x:{secret:number}):number{return x.secret;}".into(),
    );
    req.modules.insert(
        "api.ts".into(),
        "export {pick as inner} from './read.ts';".into(),
    );
    req.modules
        .get_mut("main.tsx")
        .unwrap()
        .insert_str(0, "import {inner as fetchValue} from './api.ts';");
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.calls[0].definition.file, "read.ts");
    assert_eq!(text(&req, &r.calls[0].at), "fetchValue(s)");
    assert_eq!(text(&req, &r.reads[0].origin.at), "x.secret");
    assert_eq!(r.writes[0].outcome, Outcome::Refused);
}

#[test]
fn a_search_observes_the_predicate_only_after_a_row_is_found_to_test() {
    let mut req = request(
        "const row=s.items.find(item=>item.key===s.secret); if(row!==undefined){row.key=1;} s.visible=1;",
    );
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "type State={",
        "type Item={key:number}; type State={items:Item[];",
    );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    let read = |i: usize| &r.reads[i].input;
    assert!(r.reads.iter().any(|r| r.input == Input::Membership));
    let selected = &r.writes[0].paths;
    assert_eq!(selected.len(), 1);
    assert!(
        selected[0]
            .destination
            .iter()
            .any(|&i| read(i) == &Input::Order)
    );
    let secret = Input::State("secret".into());
    assert!(selected[0].destination.iter().any(|&i| read(i) == &secret));
    let later = &r.writes[1];
    assert_eq!(later.outcome, Outcome::Runtime);
    assert!(later.paths.iter().any(|p| p.decision == Decision::Refused));
    assert!(
        later
            .paths
            .iter()
            .any(|p| p.observed.iter().all(|&i| read(i) != &secret))
    );
}

#[test]
fn an_aggregate_alias_keeps_its_state_field_and_subsequent_observations() {
    let mut req = request("const a=s.items; a.push({key:s.secret}); s.visible=s.items.length;");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "type State={",
        "type Item={key:number}; type State={items:Item[];",
    );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.writes[0].field, "items");
    assert!(r.writes[0].indirect);
    assert!(
        r.writes[1].paths[0]
            .value
            .iter()
            .any(|&i| r.reads[i].input == Input::State("secret".into()))
    );
}

#[test]
fn a_context_binding_is_live_only_on_use() {
    let mut req = request("s.visible=1; const id=issuer; s.visible=2;");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("(event,s)=>", "(event,s,{issuer})=>");
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.writes[0].outcome, Outcome::Allowed);
    assert_eq!(r.reads[0].input, Input::Context(Some("issuer".into())));
    assert_eq!(r.writes[1].outcome, Outcome::Runtime);
}

#[test]
fn a_write_in_a_helper_matches_its_verified_effect() {
    let mut req = request("save(s,s.visible); save(s,1);");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "const copy=",
        "function save(x:State,v:number):void{x.visible=v;} const copy=",
    );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.writes.len(), 2);
    assert_eq!(r.calls[0].summary, r.calls[1].summary);
    assert_eq!(r.writes[0].calls, [0]);
    assert_eq!(r.writes[1].calls, [1]);
    let response = compile_in_process(&req);
    let CompileResponse::Analyzed {
        executable: Some(p),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let report = commonfabric_core_compiler::observations::analyze(&p, req.limits).unwrap();
    let plan = &report.plans[0];
    assert_eq!(plan.flow_sites.len(), r.writes.len());
    for (w, site) in r.writes.iter().zip(&plan.flow_sites) {
        let f = &plan.executable.functions[site.function.0 as usize];
        assert!(!f.effects.writes_through_parameters.is_empty() || !f.effects.writes.is_empty());
        assert_eq!(text(&req, &w.at), "x.visible=v");
    }
}

#[test]
fn an_existing_child_and_a_mutation_result_retain_their_inputs() {
    for body in [
        "const a=[s.secret]; const box={a}; s.visible=box.a.length;",
        "const xs:number[]=[]; const n=xs.push(s.secret); s.visible=n;",
        "const a:number[]=[]; const b:number[]=[]; const xs:number[][]=[]; xs.push(a,b); a.push(s.secret); s.visible=xs.length;",
        "const m=new Map<number,number>(); const alias=m.set(1,s.secret); s.visible=alias.get(1) ?? 0;",
    ] {
        let r = report(body);
        assert!(
            r.writes
                .last()
                .unwrap()
                .paths
                .iter()
                .all(|p| p.value.contains(&0)),
            "{body}"
        );
    }
}

#[test]
fn a_changed_array_keeps_the_inputs_of_its_elements() {
    // Each body reads the secret first. Returns for each path whether the value
    // written depends on it.
    let reads = |body: &str| -> Vec<bool> {
        let r = report(body);
        let paths = &r.writes.last().unwrap().paths;
        assert!(!paths.is_empty(), "{body}");
        paths.iter().map(|path| path.value.contains(&0)).collect()
    };
    for body in [
        "const a=[s.secret,1]; const x=a.pop(); s.visible=x??0;",
        "const a=[s.secret,1]; const x=a.shift(); s.visible=x??0;",
        "const a=[1]; a.unshift(2,s.secret); s.visible=a.at(0)??0;",
        "const a=[1]; const n=a.unshift(s.secret); s.visible=n;",
        "const a=[1]; a.splice(0,1,2,s.secret); s.visible=a.at(0)??0;",
        "const a=[1]; a.splice(0,1,s.secret,2); s.visible=a.at(0)??0;",
        "const a=[1,2]; a.splice(s.secret,1); s.visible=a.at(0)??0;",
        "const a=[1,s.secret]; const gone=a.splice(0,1); s.visible=gone.at(0)??0;",
        "const a=[1,2]; a.splice(0,s.secret); s.visible=a.at(0)??0;",
        "const a=[1,2]; a[s.secret]=1; s.visible=a.at(0)??0;",
        "const a=[1,2]; a.fill(s.secret); s.visible=a.at(0)??0;",
        "const a=[1,2]; a.fill(0,s.secret); s.visible=a.at(0)??0;",
        "const a=[s.secret,2]; const b=a.reverse(); s.visible=b.at(0)??0;",
        "const a=[s.secret,2]; const b=a.sort((x,y)=>x-y); s.visible=b.at(0)??0;",
        "const a=[1,2]; const b=a.reverse(); b.push(s.secret); s.visible=a.at(0)??0;",
    ] {
        assert!(reads(body).iter().all(|&read| read), "{body}");
    }
    // `pop` returns the array itself and not a copy.
    let nested = "const a=[1]; const m=[a]; const b=m.pop(); if(b!==undefined) b.push(s.secret); s.visible=a.length;";
    assert!(reads(nested).contains(&true));
    // A new array of removed elements does not change with its source.
    for body in [
        "const secret=s.secret; const a=[1,2]; const gone=a.splice(0,1); a.push(secret); s.visible=gone.length;",
        "const secret=s.secret; const a=[1,2]; const gone=a.splice(0,1); gone.push(secret); s.visible=a.length;",
    ] {
        assert!(reads(body).iter().all(|&read| !read), "{body}");
    }
}

#[test]
fn a_selected_receiver_names_the_field_chosen_on_that_path() {
    let mut req = request("const target=s.gate?s.a:s.b; target.push({key:s.secret});");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace(
        "type State={",
        "type Item={key:number}; type State={a:Item[];b:Item[];",
    );
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(
        r.writes
            .iter()
            .map(|w| w.field.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(r.writes[0].at, r.writes[1].at);
    for w in &r.writes {
        assert_eq!(w.outcome, Outcome::Runtime);
        assert_eq!(w.paths.len(), 1);
        assert!(w.paths[0].destination.contains(&0));
    }
}

#[test]
fn destructuring_snapshots_scalars_and_never_silently_drops_a_default() {
    let mut req = request("const x=secret;");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("(event,s)=>", "(event,{secret})=>");
    let r = explain_flows(&req).unwrap().remove(0).body.unwrap();
    assert_eq!(r.reads.len(), 1);
    assert_eq!(text(&req, &r.reads[0].origin.at), "secret");
    let req = request("const {visible=s.secret}=s; s.visible=visible;");
    let h = explain_flows(&req).unwrap();
    assert_eq!(h[0].body.as_ref().unwrap_err().reason, "binding pattern");
}

#[test]
fn an_alias_selection_stays_on_its_edge_and_a_computed_write_can_overlap() {
    let r = report("const box={length:0,hidden:s.secret}; s.visible=box.length;");
    assert!(r.writes[0].paths[0].value.is_empty());
    assert_eq!(r.writes[0].outcome, Outcome::Refused);
    let r = report(
        "const xs:number[]=[]; const pick=s.gate?xs:xs; const box={pick}; s.visible=xs.length;",
    );
    assert!(
        r.writes[0]
            .paths
            .iter()
            .all(|p| p.value.is_empty() && p.control == [0])
    );
    let r = report("const box={x:0}; const k:'x'='x'; box[k]=s.secret; s.visible=box.x;");
    assert_eq!(r.writes[0].paths[0].value, [0]);
}
