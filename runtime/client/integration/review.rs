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
    oncf-send={(event)=>post({message:event.message})}/>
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

const CARDS: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite,type PatternRef,type JSX,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type Input = {title: string; saved:TrustedActionWrite<Default<{text:string}[],[]>,typeof save,"Save","Card">};
const save=handler<{title:string},Pick<Input,"saved">>(({title},s)=>{return title;});
const Card=pattern((s:PatternState<Input>)=>{const choose=save(s);return {[UI]:<button data-ui-pattern="Card" data-ui-event-integrity="Card" data-ui-action="Save" discloses={[s.title]} onClick={()=>choose({title:s.title})}>{s.title}</button>};});
type Kind=PatternRef<{title:string},{[UI]:JSX.Element}>;
type Offer = {kind:Kind};
type State = {to?:InstanceRef<{offer:Verb<Offer>}>;rows:Default<{title:string}[],[]>; kinds:Default<{kind:Kind}[],[]>};
const offer=handler<Offer,Pick<State,"kinds">>(({kind},s)=>{s.kinds.push({kind});});
const add=handler<void,State>((_,s)=>{if(s.to!==undefined)s.to.offer({kind:Card.bind({})});});
const populate = handler<void,State>((_,s)=>{
  s.rows.push({title:"One"});
  s.rows.push({title:"Two"});
  s.rows.push({title:"Three"});
});
export default pattern((s:PatternState<State>)=>({offer:offer(s),[UI]:<div><button onClick={populate(s)}>Populate</button>{s.rows.map(r=><Card title={r.title}/>)}{s.to!==undefined ? <button onClick={add(s)}>Add</button> : <span/>}{s.kinds.map(r=><r.kind title="Value"/>)}</div>}));
"#;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let (room, settings, _) = install(&dir, 7, SOURCE);
    let (cards, _, supplier) = install(&dir, 8, CARDS);
    let key = SigningKey::from_seed(&[99; 32]);
    std::fs::write(
        dir.join("room.json"),
        json!({"identity":key.did().to_string(), "room":room, "cards":cards,"supplier":supplier})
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
                "Compiled-row server listening on {}",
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

fn install(
    dir: &std::path::Path,
    n: u8,
    source: &str,
) -> (
    serde_json::Value,
    commonfabric_core_server::directory::CreationPolicy,
    Option<serde_json::Value>,
) {
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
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
    installed::create(dir, n, &SigningKey::from_seed(&[1; 32]), &plan);
    let mut store = Store::open(installed::path(dir, n)).unwrap();
    let files = SourceFiles {
        entry: request.entry,
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: output.updated_lock.to_json().unwrap().into_bytes(),
    };
    let links: Vec<_> = output
        .links
        .iter()
        .map(|link| decode_executable(&link.plan_bytes).unwrap())
        .collect();
    let mut plans: Vec<_> = links
        .iter()
        .map(|plan| SourcePlan {
            plan,
            entry: &files.entry,
            export: "Card",
            debug: None,
        })
        .collect();
    plans.push(SourcePlan {
        plan: &plan,
        entry: &files.entry,
        export: "default",
        debug: None,
    });
    store
        .install_plans_with_source(&plans, &files.record("compiler-1").unwrap(), Some(&files))
        .unwrap();
    let instance = store.configured_instance(plan.header.lineage).unwrap();
    store.park().unwrap();
    installed::synthetic(dir, n, &plan);
    let address =
        json!({"view":view.0,"space":hex(&installed::id(n)),"instance":hex(instance.as_bytes())});
    if source == CARDS {
        use commonfabric_core_exec::space_instance::{
            PrincipalId, Session, SpaceInstance, admin::instance_interface,
        };
        use commonfabric_core_ir::plan::InputId;
        use commonfabric_core_store::instances::{Binding, InstanceSource, Source};
        // A stored pattern value comes from another instance. Bind the
        // supplier's destination to the first instance of the cards page.
        let input = InputId(output.updated_lock.exports.active["input:entry#default.to"]);
        let interface = instance_interface(&plan, &plan.inputs[&input]).unwrap();
        let edge = InstanceSource {
            instance: *instance.as_bytes(),
            provider: output.plan_hash,
            consumer: output.plan_hash,
            input: input.0,
            interface: interface.0,
            label: 0,
        };
        let to = Binding {
            source: Source::Instance(edge),
            fields: Default::default(),
            allow_skip: false,
        };
        let principal = PrincipalId(installed::id(1));
        let session = Session {
            principal,
            session_signing_key: principal.0,
            acts_for: false,
        };
        let store = Store::open(installed::path(dir, n)).unwrap();
        let mut space = SpaceInstance::open(store, false).unwrap();
        let supplier = space
            .instantiate_event(
                session,
                plan.header.lineage,
                &[(input, to)].into(),
                false,
                8,
                Some((&[42; 32], 1)),
            )
            .unwrap();
        space.into_store().unwrap().park().unwrap();
        let mut other = address.clone();
        other["instance"] = json!(hex(supplier.instance_id.as_bytes()));
        return (address, Default::default(), Some(other));
    }
    let commonfabric_core_ir::plan::EventBindingTarget::Reviewed { handler, .. } =
        &template.reviewed(0).unwrap().target
    else {
        panic!("Expected reviewed submitter");
    };
    let settings=serde_json::from_value(json!({"reviewed_actions":[{
        "plan":hex(&output.plan_hash),"kind":"template","verb":handler.0,
        "template":hex(&template_hash(template).unwrap()),"action":"0","purpose":"add note","inputs":{"0":"text"}
    }]})).unwrap();
    (address, settings, None)
}
