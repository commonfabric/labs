//! Handler writes freeze the selected contents. Later projections keep the
//! identity of the field that supplied their receiver.

use super::*;
use std::collections::BTreeSet;

fn with_state(fields: &str, body: &str) -> Report {
    let mut req = request(body);
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("type State={", &format!("type State={{{fields}"));
    explain_flows(&req).unwrap().remove(0).body.unwrap()
}

fn value_reads(report: &Report, write: usize) -> BTreeSet<&str> {
    report.writes[write].paths[0]
        .value
        .iter()
        .filter_map(|&i| match &report.reads[i].input {
            Input::State(name) => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn replacing_a_state_array_separates_old_local_and_staged_contents() {
    let r = with_state(
        "items:number[];",
        "const old=s.items;
         old.push(s.secret);
         const next:number[]=[s.visible];
         s.items=next;
         next.push(s.variable);
         s.items.push(1);
         s.visible=old.length;
         s.visible=s.items.length;",
    );
    assert_eq!(r.writes.len(), 5);
    let [old, local, staged] = &r.mutations[..] else {
        panic!("expected three mutations, got {:?}", r.mutations);
    };
    assert!(old.escapes && staged.escapes && !local.escapes);
    assert_ne!(old.affected, staged.affected);
    assert_ne!(local.affected, staged.affected);
    assert_eq!(r.writes[2].field, "items");
    assert!(r.writes[2].indirect);
    assert_eq!(value_reads(&r, 3), ["items", "secret"].into());
    assert_eq!(value_reads(&r, 4), ["visible", "items"].into());
}

#[test]
fn a_state_record_copies_nested_values_and_keeps_sibling_reads_separate() {
    let r = with_state(
        "box:{left:number[];right:number[]};",
        "const xs:number[]=[s.visible];
         s.box={left:xs,right:[s.secret]};
         xs.push(s.variable);
         const copy=s.box.left;
         copy.push(1);
         s.visible=s.box.left.length;
         s.visible=s.box.right.length;",
    );
    assert_eq!(r.writes.len(), 4);
    assert!(!r.mutations[0].escapes);
    assert!(r.mutations[1].escapes);
    assert_eq!(r.writes[1].field, "box");
    assert_eq!(value_reads(&r, 2), ["visible", "box"].into());
    assert_eq!(value_reads(&r, 3), ["secret", "box"].into());
}

#[test]
fn a_local_record_can_carry_an_alias_of_an_external_receiver() {
    let r = with_state(
        "items:number[];other:number[];",
        "const box={xs:s.items,ys:s.other}; box.xs.push(1); box.ys.push(2);",
    );
    assert_eq!(r.writes.len(), 2);
    assert_eq!(r.writes[0].field, "items");
    assert_eq!(r.writes[1].field, "other");
    assert!(r.writes.iter().all(|w| w.indirect && w.runtime_ceiling));
}

#[test]
fn a_nested_receiver_preserves_the_field_selected_on_each_path() {
    let r = with_state(
        "a:number[][];b:number[][];",
        "const groups=s.gate?s.a:s.b;
         const found=groups.at(s.visible);
         if(found!==undefined){const items=found; items.push(s.secret);}",
    );
    assert_eq!(r.writes.len(), 2);
    assert_eq!(r.writes[0].at, r.writes[1].at);
    for (w, field) in r.writes.iter().zip(["a", "b"]) {
        assert_eq!(w.field, field);
        assert!(w.indirect && w.runtime_ceiling);
        assert_eq!(w.paths.len(), 1);
        let path = &w.paths[0];
        for name in ["gate", field, "visible"] {
            assert!(
                path.destination
                    .iter()
                    .any(|&i| matches!(&r.reads[i].input, Input::State(n) if n == name))
            );
        }
    }
}

fn binding_request(handler_state: &str, patterns: &str) -> CompileRequest {
    let mut req = request("");
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = format!(
        r#"import {{handler,pattern,type PatternState,type Confidential,type MaxConfidentiality,
                  type Verb,type WriteAuthorizedBy}} from '@commonfabric/pattern-language';
type Team=readonly [{{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}}];
type Public={{secret:number;out:number}};
type Restricted={{secret:Confidential<number,Team>;out:number}};
type Shared={{secret:Confidential<number,Team>;out:MaxConfidentiality<number,Team>}};
const copy=handler<void,{handler_state}>((_,s)=>{{s.out=s.secret;}});
{patterns}"#
    );
    req
}

#[test]
fn a_pattern_can_supply_a_wider_write_ceiling_than_the_handler_declares() {
    let req = binding_request(
        "Restricted",
        "export const App=pattern((s:PatternState<Shared>)=>({copy:copy(s)}));",
    );
    let h = explain_flows(&req).unwrap().remove(0);
    assert_eq!(h.body.unwrap().writes[0].outcome, Outcome::Allowed);
    assert!(h.diagnostics.is_empty());
    assert!(matches!(
        check_types(&req),
        CompileResponse::Analyzed { .. }
    ));
    assert!(matches!(
        compile_in_process(&req),
        CompileResponse::Analyzed {
            executable: Some(_),
            ..
        }
    ));
}

#[test]
fn a_pattern_can_supply_a_confidential_read_floor_omitted_by_the_handler() {
    let req = binding_request(
        "Public",
        "export const App=pattern((s:PatternState<Restricted>)=>({copy:copy(s)}));",
    );
    let h = explain_flows(&req).unwrap().remove(0);
    assert_eq!(h.body.unwrap().writes[0].outcome, Outcome::Refused);
    assert_eq!(h.diagnostics[0].rule, "D18");
    for response in [check_types(&req), compile_in_process(&req)] {
        assert!(
            matches!(&response, CompileResponse::Rejected(ds) if ds[0].rule=="D18"),
            "{response:?}"
        );
    }
}

#[test]
fn each_owning_pattern_has_its_own_state_even_when_a_handler_is_bound_twice() {
    let req = binding_request(
        "Public",
        "const First=pattern((s:PatternState<Shared>)=>({a:copy(s),b:copy(s)}));
         const Second=pattern((s:PatternState<Restricted>)=>({copy:copy(s)}));
         export const Third=pattern((s:PatternState<Public>)=>({out:s.out}));",
    );
    let handlers = explain_flows(&req).unwrap();
    assert_eq!(handlers.len(), 2);
    assert_eq!(handlers[0].at, handlers[1].at);
    for (h, state, expected) in [
        (&handlers[0], "Shared", Outcome::Allowed),
        (&handlers[1], "Restricted", Outcome::Refused),
    ] {
        let (file, start) = h.pattern.as_ref().unwrap();
        assert_eq!(file, "main.tsx");
        assert!(
            req.modules[file][*start as usize..]
                .starts_with(&format!("pattern((s:PatternState<{state}>"))
        );
        assert_eq!(h.body.as_ref().unwrap().writes[0].outcome, expected);
    }
}

#[test]
fn a_shared_handler_names_the_owner_of_each_diagnostic_at_the_same_span() {
    let mut req = request("");
    req.modules.insert(
        req.entry.clone(),
        r#"
import {handler,pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
type Loose={secret:number;visible:number;gate:boolean};
type A={secret:Confidential<number,Team>;visible:number;gate:boolean};
type B={secret:Confidential<number,Team>;visible:number;gate:Confidential<boolean,Team>};
const copy=handler<void,Loose>((_,s)=>{if(s.gate){if(s.secret>0)return;}s.visible=1;});
export default pattern((s:PatternState<A>)=>({copy:copy(s)}));
export const Second=pattern((s:PatternState<B>)=>({copy:copy(s)}));"#
            .into(),
    );
    for response in [check_types(&req), compile_in_process(&req)] {
        let CompileResponse::Rejected(ds) = response else {
            panic!("expected two diagnostics")
        };
        assert_eq!(ds.len(), 2, "{ds:?}");
        assert_eq!((ds[0].line, ds[0].column), (ds[1].line, ds[1].column));
        assert_eq!(ds[0].severity, Severity::Error);
        assert_eq!(ds[1].severity, Severity::Notice);
        assert!(ds[0].message.contains("Bound by Second at"), "{ds:?}");
        assert!(ds[1].message.contains("Bound by default at"), "{ds:?}");
    }
}

#[test]
fn handler_captures_reach_the_owning_pattern_but_unused_declarations_keep_their_schema() {
    let req = binding_request(
        "Public",
        "const bind=handler<void,Public>((_,s)=>{const action=copy(s);});
         const unused=handler<void,Restricted>((_,s)=>{s.out=s.secret;});
         const Other=pattern((s:PatternState<Shared>)=>({out:s.out}));
         export const App=pattern((s:PatternState<Restricted>)=>({bind:bind(s)}));",
    );
    let handlers = explain_flows(&req).unwrap();
    let [copy, bind, unused] = handlers.as_slice() else {
        panic!("{handlers:?}");
    };
    assert!(bind.pattern.is_some());
    assert_eq!(copy.pattern, bind.pattern);
    assert_eq!(
        copy.body.as_ref().unwrap().writes[0].outcome,
        Outcome::Refused
    );
    assert!(unused.pattern.is_none());
    assert_eq!(
        unused.body.as_ref().unwrap().writes[0].outcome,
        Outcome::Refused
    );
}

#[test]
fn one_pattern_cannot_add_or_remove_a_refusal_from_an_unused_handler() {
    for (declared, actual, expected) in [
        ("Public", "Restricted", Outcome::Allowed),
        ("Restricted", "Public", Outcome::Refused),
        ("Restricted", "Shared", Outcome::Refused),
    ] {
        let req = binding_request(
            declared,
            &format!(
                "const save=handler<void,Public>((_,s)=>{{s.out=1;}});
                 export const App=pattern((s:PatternState<{actual}>)=>({{save:save(s)}}));"
            ),
        );
        let handlers = explain_flows(&req).unwrap();
        let [copy, save] = handlers.as_slice() else {
            panic!("{handlers:?}");
        };
        assert!(copy.pattern.is_none());
        assert!(save.pattern.is_some());
        assert_eq!(copy.body.as_ref().unwrap().writes[0].outcome, expected);
        assert!(save.diagnostics.is_empty());
        match check_types(&req) {
            CompileResponse::Analyzed { diagnostics, .. } => {
                assert_eq!(expected, Outcome::Allowed);
                assert!(diagnostics.is_empty());
            }
            CompileResponse::Rejected(diagnostics) => {
                assert_eq!(expected, Outcome::Refused);
                assert_eq!(diagnostics, copy.diagnostics);
                assert_eq!(diagnostics[0].rule, "D18");
            }
        }
    }
}

#[test]
fn a_single_pattern_keeps_unbound_actions_in_the_locked_plan() {
    let mut req = binding_request(
        "Public",
        "export const App=pattern((s:PatternState<Public>)=>({out:s.out}));",
    );
    let emit = |req: &CompileRequest| match compile_in_process(req) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan,
        response => panic!("{response:?}"),
    };
    let plan = emit(&req);
    assert!(plan.updated_lock.handlers.active.contains_key("entry#copy"));
    assert!(plan.flows.iter().any(|v| v.sink == "write to out"));
    req.lock = Some(plan.updated_lock.clone());
    req.lock_mode = LockMode::Check;
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("const copy=", "export const copy=");
    assert!(explain_flows(&req).unwrap()[0].pattern.is_none());
    let replay = emit(&req);
    assert_eq!(replay.updated_lock, plan.updated_lock);
    assert_eq!(replay.plan_bytes, plan.plan_bytes);
}

#[test]
fn write_authorization_on_a_direct_export_keeps_the_destination_live() {
    let req = binding_request(
        "Public",
        "type Output={out:WriteAuthorizedBy<number,typeof copy>;copy:Verb<void>};
         export const App=pattern<Public,Output>(s=>({out:s.out,copy:copy(s)}));",
    );
    let h = explain_flows(&req).unwrap().remove(0);
    let r = h.body.unwrap();
    assert!(r.writes[0].runtime_ceiling);
    assert_eq!(r.writes[0].outcome, Outcome::Runtime);
}

#[test]
fn a_reexported_handler_uses_the_calling_patterns_state() {
    let mut req = request("");
    req.modules.insert(
        "copy.ts".into(),
        r#"import {handler} from '@commonfabric/pattern-language';
           export const copy=handler<void,{a:number;b:number}>((_,s)=>{s.b=s.a;});"#
            .into(),
    );
    req.modules.insert(
        "bridge.ts".into(),
        "export {copy as save} from './copy.ts';".into(),
    );
    req.modules.insert(
        "main.tsx".into(),
        r#"import {pattern,type PatternState,type Confidential} from '@commonfabric/pattern-language';
           import {save} from './bridge.ts';
           type Team=readonly [{type:'https://commonfabric.org/cfc/atom/User';subject:'alice'}];
           type S={a:Confidential<number,Team>;b:number};
           const Other=pattern((s:PatternState<{b:number}>)=>({b:s.b}));
           export const App=pattern((s:PatternState<S>)=>({save:save(s)}));"#.into(),
    );
    let handlers = explain_flows(&req).unwrap();
    assert_eq!(handlers.len(), 1);
    let h = &handlers[0];
    assert_eq!(h.at.file, "copy.ts");
    assert_eq!(h.pattern.as_ref().unwrap().0, "main.tsx");
    assert_eq!(h.body.as_ref().unwrap().writes[0].outcome, Outcome::Refused);
}

#[test]
fn an_absent_input_cannot_borrow_a_handlers_declared_floor() {
    let req = binding_request(
        "Restricted",
        "export const App=pattern((s:PatternState<{out:number}>)=>({copy:copy({secret:1,out:s.out})}));",
    );
    let h = explain_flows(&req).unwrap().remove(0);
    assert!(h.pattern.is_some());
    let residual = h.body.unwrap_err();
    assert_eq!(text(&req, &residual.at), "s.secret");
    assert!(h.diagnostics.is_empty());
}

fn receiver_request(body: &str) -> CompileRequest {
    let mut req = request(body);
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source
        .replace("type PatternState", "type Writable,type PatternState")
        .replace(
            "type State={",
            "interface Item{value:number}
             type State={items:Confidential<Item[],Team>;link:Writable<Confidential<number,Team>>;",
        );
    req
}

#[test]
fn selecting_a_collection_or_a_writable_for_a_write_does_not_read_its_value() {
    for body in [
        "s.items.push({value:1}); s.visible=1;",
        "const alias=s; alias.items.push({value:1}); s.visible=1;",
        "s.link.set(0); s.visible=1;",
        "const alias=s.link; alias.set(0); s.visible=1;",
        "const alias=s.link; s.visible=1;",
    ] {
        let req = receiver_request(body);
        let report = explain_flows(&req).unwrap().remove(0).body.unwrap();
        let write = report.writes.last().unwrap();
        assert_eq!(write.field, "visible");
        assert_eq!(write.outcome, Outcome::Allowed, "{body}");
        assert!(write.paths[0].observed.is_empty(), "{body}");
        assert!(matches!(
            check_types(&req),
            CompileResponse::Analyzed { .. }
        ));
        let response = compile_in_process(&req);
        assert!(
            matches!(
                response,
                CompileResponse::Analyzed {
                    executable: Some(_),
                    ..
                }
            ),
            "{body}: {response:?}"
        );
    }
}

#[test]
fn reads_of_a_collection_or_through_a_writable_still_constrain_later_writes() {
    for body in [
        "s.visible=s.items.length;",
        "s.items.push({value:s.items.length}); s.visible=1;",
        "const snapshot=s.items; s.visible=1;",
        "s.visible=s.link.get();",
        "const alias=s.link; s.visible=alias.get();",
    ] {
        let req = receiver_request(body);
        let report = explain_flows(&req).unwrap().remove(0).body.unwrap();
        assert_eq!(
            report.writes.last().unwrap().outcome,
            Outcome::Refused,
            "{body}"
        );
        for response in [check_types(&req), compile_in_process(&req)] {
            assert!(
                matches!(&response, CompileResponse::Rejected(ds) if ds[0].rule=="D18"),
                "{body}: {response:?}"
            );
        }
    }
}
