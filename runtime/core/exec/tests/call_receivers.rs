//! Where a compiled handler takes the instances that it calls from.
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::across::receiver::{Source, receivers};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::InstalledPlan;

/// Compiles a view with one handler besides `connect`, or with a button that
/// has no handler of its own.
fn view(handler: &str, button: &str) -> ExecutablePlan {
    let source = format!(
        r#"
import {{pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,UI}}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{{n:number;add:Verb<{{by:number}}>}}>;
type State = {{
    board?:Board; other?:Board; saved:Default<number,3>;
    entries:Default<{{name:string;board:Board}}[],[]>;
}};
{handler}
export const View = pattern((s:PatternState<State>)=>{{
    const {{board}}=s;
    return {{n:board?.n,[UI]:<div>{button}</div>}};
}});"#
    );
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let hash = PlanHash(compiled.plan_hash);
    InstalledPlan::install(&compiled.plan_bytes, hash)
        .unwrap()
        .verified()
        .executable()
        .clone()
}

/// The places that the view's only handler takes instances from.
fn found(handler: &str, button: &str) -> Vec<Source> {
    let plan = view(handler, button);
    let mut handlers = plan.handlers.keys();
    let (Some(&handler), None) = (handlers.next(), handlers.next()) else {
        panic!("{:?}", plan.handlers)
    };
    receivers(&plan, handler).into_iter().collect()
}

/// The same for a handler with the given body.
fn body(body: &str) -> Vec<Source> {
    found(
        &format!("const go = handler<void,State>((_,s)=>{{{body}}});"),
        "<button onClick={go(s)}>Go</button>",
    )
}

#[test]
fn a_button_receives_the_instance_with_its_event() {
    let sources = found(
        "",
        "{board!==undefined && <button onClick={()=>board.add({by:1})}>Go</button>}",
    );
    assert!(
        matches!(sources.as_slice(), [Source::Event(_)]),
        "{sources:?}"
    );
}

#[test]
fn a_handler_takes_the_instance_from_its_state() {
    let sources = body("if (s.board!==undefined) s.board.add({by:s.saved});");
    assert_eq!(sources.len(), 1, "{sources:?}");
    assert!(!matches!(sources[0], Source::Event(_)), "{sources:?}");
}

#[test]
fn a_handler_can_take_instances_from_several_places() {
    let sources = body(
        "if (s.saved===3 && s.board!==undefined) s.board.add({by:1});
        if (s.other!==undefined) s.other.add({by:1});",
    );
    assert_eq!(sources.len(), 2, "{sources:?}");
}

#[test]
fn a_handler_can_take_the_instance_from_a_list() {
    let sources =
        body("const first=s.entries.at(0); if (first!==undefined) first.board.add({by:1});");
    assert_eq!(sources.len(), 1, "{sources:?}");
}

#[test]
fn a_handler_without_a_call_has_no_receiver() {
    assert_eq!(body("if (s.board!==undefined) s.saved=s.board.n;"), []);
}
