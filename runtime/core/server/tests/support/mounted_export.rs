//! A presenter subscribes to its own UI while the provider's web UI stays mounted.
//! A reviewed export and an unrelated web handler have the same number.

use super::*;
use commonfabric_core_client::{Client, Credentials, Journal, Read, parse_lenient};
use commonfabric_core_ir::plan::{ExecutablePlan, InputId, RefKind, TypeDef};
use commonfabric_core_store::instances::{Binding, InstanceSource, Source};
use serde_json::{Value as Json, json};

const PROVIDER: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State = {
  level: Default<number,20>;
  saved: TrustedActionWrite<Default<boolean,false>,typeof file,"Save","SaveSurface">;
};
const file = handler<void,State>((_,s)=>{s.saved=true;});
const close = handler<void,State>((_,s)=>{s.level=90;});
export const Topics = pattern((s:PatternState<State>)=>({
  file:file(s), saved:s.saved, level:s.level,
  [UI]: <div data-ui-pattern="SaveSurface" data-ui-event-integrity="SaveSurface">
    {s.saved ? "Saved" : "Ready"}
    <button data-ui-action="Save" discloses={[]} onClick={file(s)}>Save</button>
    <button onClick={close(s)}>Close</button>
  </div>
}));
"#;

const PRESENTER: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
interface Input { page: InstanceRef<{level:number; saved:boolean}> }
interface View { bind_review:string }
export const Panel = pattern((s:PatternState<Input>)=>({
  ...s.page, owner:s.page,
  native_terminal:(view:View)=>({
    action:"", key:"", kind:"tui-stack",
    children:{s000:{action:view.bind_review,children:false,key:"",kind:"trusted-slot"}}
  })
}));
"#;

pub(super) fn install(
    store: &mut Store,
    source: &str,
    name: &str,
    plan: &ExecutablePlan,
    compiled: &commonfabric_core_compiler::CompiledPlan,
) {
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan,
                entry: &files.entry,
                export: name,
                debug: Some(&compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
}

// The positional output's first child has a single action descriptor.
fn descriptor(packet: &Json) -> Json {
    let edit = packet["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["op"] == "update")
        .unwrap();
    let tree = edit["fields"].as_object().unwrap().values().next().unwrap();
    serde_json::from_str(tree["1"]["0"]["0"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn signed_presenter_gesture_uses_the_provider_verb_despite_a_mounted_handler_collision() {
    let dir = tempfile::tempdir().unwrap();
    let provider = board_export(PROVIDER, true);
    let (plan, hash) = decode_hashed_executable(&provider.plan_bytes).unwrap();
    let collision = provider.updated_lock.handlers.active["entry#close"];
    let handler = plan.interface.verbs[&VerbId(collision)].handler;
    assert_ne!(handler.0, collision);
    assert!(plan.interface.reviewed_writers.contains(&handler));
    let presenter = compile_board(PRESENTER);
    let (panel, panel_hash) = decode_hashed_executable(&presenter.plan_bytes).unwrap();
    installed::synthetic(dir.path(), 7, &plan);
    let file = installed::path(dir.path(), 7);
    let mut store = Store::open(&file).unwrap();
    let instance = *store
        .configured_instance(plan.header.lineage)
        .unwrap()
        .as_bytes();
    install(&mut store, PROVIDER, "Topics", &plan, &provider);
    install(&mut store, PRESENTER, "Panel", &panel, &presenter);
    let input = InputId(presenter.updated_lock.exports.active["input:entry#Panel.page"]);
    let slot = &panel.inputs[&input];
    let TypeDef::Reference {
        kind: RefKind::Instance { interface },
    } = panel.types[slot.ty.0 as usize]
    else {
        panic!(
            "Expected an instance input: {:?}",
            panel.types[slot.ty.0 as usize]
        )
    };
    let edge = Binding {
        source: Source::Instance(InstanceSource {
            instance,
            provider: hash.0,
            consumer: panel_hash.0,
            input: input.0,
            interface: interface.0,
            label: 0,
        }),
        fields: Default::default(),
        allow_skip: false,
    };
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal: PrincipalId(installed::id(1)),
        session_signing_key: installed::id(1),
        acts_for: false,
    };
    let members = presenter
        .updated_lock
        .exports
        .active
        .iter()
        .filter_map(|(key, id)| key.starts_with("member:").then_some(InputId(*id)))
        .collect();
    let panel_id = core
        .instantiate_resolved(
            commonfabric_core_exec::space_instance::Creation {
                session,
                lineage: panel.header.lineage,
                bindings: &[(input, edge)].into(),
                is_root: false,
                now_ms: 9,
                operation: Some((&[4; 32], 1)),
            },
            &members,
            None,
            |_, _| Ok(None),
        )
        .unwrap()
        .instance_id;
    core.into_store().unwrap().park().unwrap();

    let (addr, stop, task) = installed::serve(dir.path()).await;
    let base = format!("cf://{addr}/{}/cfrow1:", socket::key(7).did());
    let source = format!("{base}{}", hex::encode(instance));
    let address = format!("{base}{}", hex::encode(panel_id.as_bytes()));
    let verb = parse_lenient(&format!("{source}/file"), None).unwrap();
    let output = parse_lenient(&format!("{address}/native_terminal"), None).unwrap();
    let slot = "[UI.terminal]";
    let template = json!({"version":2,"slot":slot,"verb":"file","field":"level",
        "disabledBy":"saved","action":"Save","surface":"SaveSurface","integrity":"SaveSurface",
        "minimum":0,"maximum":100});
    let grant = json!({"address":address,"source":source,"plan":hex::encode(panel_hash.0),
        "providerPlan":hex::encode(hash.0),"verbs":["file"]});
    let pin = json!({"slot":slot,"grant":grant,"verbs":{"file":verb.to_string()},"template":template.to_string()});
    let folder = file.with_file_name("presentations");
    fs::create_dir(&folder).unwrap();
    let register = |spec: &Json| {
        let mut cfg = grant.clone();
        cfg["graph"] = json!({"presentations":{(slot):"native_terminal"},"actions":{},"lets":[],"reviewVerb":"file","mounts":{(slot):spec.to_string()}});
        fs::write(
            folder.join(hex::encode(panel_id.as_bytes())),
            serde_json::to_vec(&cfg).unwrap(),
        )
        .unwrap();
    };
    register(&template);
    let credentials = Credentials {
        signer: socket::key(1),
        chain: vec![],
        scope: None,
        deployment: Some(socket::key(99).did().clone()),
    };
    let mut client = Client::connect_engine(
        &format!("ws://{addr}"),
        std::sync::Arc::new(credentials),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    let mut stream = client.engine_deliveries().unwrap();
    let mount = client
        .mount_view(&parse_lenient(&source, None).unwrap(), Read::default())
        .await
        .unwrap();
    let mut browser = Core::default();
    browser
        .native_deliver(&stream.next().await.unwrap().bytes)
        .unwrap();
    let now = || commonfabric_core_client::now() as f64;
    assert!(browser.native_tick(mount.id(), now()).unwrap().is_some());
    let mut parameters = vec![1, 0, 0, 0, 3];
    parameters.extend(0f64.to_le_bytes());
    let mut rows = client
        .follow_handle(
            &output,
            Read {
                count: Some(1),
                parameters,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let packet = rows.labeled().await.unwrap().json;
    // The test activates immediately. A challenge in transit and integer
    // rounding can leave the lease clock just behind the render. The server
    // runs on this machine, so receipt time bounds the render from above.
    let received = commonfabric_core_client::now();
    let lag = received.saturating_sub(client.gesture_time_ms());
    if lag > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(lag)).await;
    }
    assert!(client.gesture_time_ms() >= received);
    let mut proof = descriptor(&packet);
    for key in ["position", "user_position", "render_seq", "sub_id"] {
        proof[key] = packet[key].clone();
    }
    assert_eq!(proof["shown"]["verb"], collision.to_string());
    assert_eq!(proof["locked"], false);

    // The original activation is still authentic, but the independently
    // installed UI declaration has changed since this delivery.
    let mut wrong = template.clone();
    wrong["surface"] = json!("Other");
    register(&wrong);
    let refused = client
        .mounted_gesture(&verb, [11; 32], &proof, &pin)
        .await
        .unwrap();
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(refused["class"], "evidence", "{refused}");
    register(&template);
    let reply = client
        .mounted_gesture(&verb, [12; 32], &proof, &pin)
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let update = tokio::time::timeout(std::time::Duration::from_secs(10), rows.labeled())
        .await
        .expect("Expected the provider update")
        .unwrap();
    let after = descriptor(&update.json);
    assert_eq!(after["locked"], true);
    assert_eq!(after["shown"]["level"], "20");
    // A host that lost the reply asks under the same ID.
    let asked = client.replay([12; 32]).await.unwrap();
    assert_eq!(asked["status"], "committed", "{asked}");
    assert_eq!(asked["position"], reply["position"]);
    rows.unfollow().await.unwrap();
    mount.unmount().await.unwrap();
    drop(client);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
