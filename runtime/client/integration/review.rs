//! Runs a signed directory with a pinned input and a self-declared submitter.

#[allow(dead_code)]
#[path = "../../core/server/tests/support/installed.rs"]
mod installed;

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{ViewId, decode_executable, template_hash};
use commonfabric_core_server::{
    auth::{Auth, hex},
    http::serve_directory,
};
use commonfabric_core_store::binding::{SourceFiles, SourcePlan, Store};
use serde_json::json;

const SOURCE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
type Room = {title:Default<string,"Garden room">; messages:TrustedActionWrite<{text:string}[],typeof send,"Send","Room">; notes:TrustedActionWrite<{text:string}[],typeof addNote,"AddNote","Room">};
const rename=handler<{},Room>((_,s)=>{s.title=s.title==="Garden room"?"Mint room":"Garden room";});
const send=handler<{message:string},Room>(({message},s)=>{s.messages.push({text:message});});
const addNote=handler<{text:string},Room>(({text},s)=>{s.notes.push({text});});
export default pattern((s:PatternState<Room>)=>{
  const submit=addNote(s);
  const post=send(s);
  return {[UI]:<div>
  <strong>{s.title}</strong>
  <cf-submit-input discloses={[s.title]} data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" onSubmit={addNote(s)}/>
  <cf-message-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Send" discloses={[s.title]}
    oncf-send={(event:{detail:{message:string}})=>post(event.detail)}/>
  <form data-ui-pattern="Room" data-ui-event-integrity="Room">
    <input aria-label="Native input" />
    <button type="submit" discloses={[s.title]} data-ui-action="AddNote" onClick={()=>submit({text:"Water herbs"})}>Water herbs</button>
  </form>
  <div data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" discloses={[s.title]}
    onClick={s.title !== "" ? ()=>submit({text:"Pick mint"}) : undefined}>
    <small>{s.title}</small><span>Pick mint</span><span role="radio">Weekly</span>
    <cf-message-input />
  </div>
  <div role="button" data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" discloses={[s.title]} onClick={()=>submit({text:"Water lilies"})}>Water lilies</div>
  <button type="button" onClick={rename(s)}>Rename room</button>
  <cf-input aria-label="Quick note" data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" discloses={[s.title]}
    oncf-submit={()=>submit({text:"Thin carrots"})}/>
  <cf-textarea data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="AddNote" discloses={[s.title]}
    oncf-submit={()=>submit({text:"Cut basil"})}/>
  {s.notes.map(note=><p>{note.text}</p>)}
  {s.messages.map(note=><p>{note.text}</p>)}
</div>};
});
"#;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), SOURCE.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let response = compile_in_process(&request);
    let CompileResponse::Analyzed {
        executable: Some(output),
        ..
    } = response
    else {
        panic!("Room did not compile: {response:?}")
    };
    let plan = decode_executable(&output.plan_bytes).unwrap();
    let view = ViewId(output.updated_lock.root_view_id().unwrap());
    let template = &plan.templates[&plan.views[&view].template.unwrap()];
    installed::synthetic(&dir, 7, &plan);
    let mut store = Store::open(installed::path(&dir, 7)).unwrap();
    let files = SourceFiles {
        entry: request.entry,
        modules: [("main.tsx".into(), SOURCE.as_bytes().to_vec())].into(),
        lock: output.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &files.record("compiler-1").unwrap(),
            Some(&files),
        )
        .unwrap();
    let instance = store.configured_instance(plan.header.lineage).unwrap();
    store.park().unwrap();
    let commonfabric_core_ir::plan::EventBindingTarget::Reviewed { handler, .. } =
        &template.reviewed(0).unwrap().target
    else {
        panic!("Expected reviewed submitter");
    };
    let settings=serde_json::from_value(json!({"reviewed_actions":[{
        "plan":hex(&output.plan_hash),"kind":"template","verb":handler.0,
        "template":hex(&template_hash(template).unwrap()),"action":"0","purpose":"add note","inputs":{"0":"text"}
    }]})).unwrap();
    let key = SigningKey::from_seed(&[99; 32]);
    std::fs::write(
        dir.join("room.json"),
        json!({
            "identity":key.did().to_string(),"view":template.view.0,"space":hex(&installed::id(7)),
            "instance":hex(instance.as_bytes())
        })
        .to_string(),
    )
    .unwrap();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            eprintln!(
                "Common Fabric server listening on {}",
                listener.local_addr().unwrap()
            );
            serve_directory(
                listener,
                dir.join("public"),
                Auth::new(key, Default::default()).unwrap(),
                dir.join("spaces"),
                settings,
                Default::default(),
                std::future::pending(),
            )
            .await
            .unwrap();
        });
}
