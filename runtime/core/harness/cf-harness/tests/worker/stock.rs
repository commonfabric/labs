//! T-EFFECT-21 runs the binary against the signed directory and its stock
//! connector, with a scripted model to hold the run at its first milestone.
use super::support::{LIMIT, World, calls, held, says};
#[allow(dead_code)]
#[path = "../../../../server/tests/support/installed.rs"]
mod installed;

use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal, Read};
use commonfabric_core_exec::outbox::SinkSpec;
use commonfabric_core_exec::space_instance::{Session, SpaceInstance};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::Auth,
    connectors::{Harness, Registry, SinkBinding},
    directory::{
        Directory,
        system::{REQUESTS, REQUESTS_SOURCE},
    },
    http::serve,
};
use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    labels::{Grant, LabelStore},
};
use serde_json::Value as Json;
use serde_json::json;
use std::sync::Arc;
use std::{fs, net::SocketAddr, path::Path};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

const SINK: [u8; 32] = [8; 32];
const GRANT: [u8; 32] = [9; 32];
const SITE: SiteId = SiteId([10; 32]);

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

fn principal() -> PrincipalId {
    PrincipalId(key(1).did().to_bytes())
}

fn install_grant(store: &mut Store, grant: bool) {
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| {
            tx.intern_class(Label::default())?;
            if grant {
                tx.record_grant(Grant {
                    id: GRANT,
                    resource: SINK,
                    kind: "send".into(),
                    grantee: Atom::User(key(1).did().to_string()),
                    deadline: None,
                })?;
            }
            Ok(())
        })
        .unwrap();
}

fn spec() -> SinkSpec {
    SinkSpec {
        sink_id: SINK,
        ceiling: vec![],
        integrity: vec![],
        response_confidentiality: vec![],
        repeatable: true,
        idempotent: true,
        max_retries: 0,
        max_response_bytes: 4096,
    }
}

fn install_queue(dir: &Path) -> [u8; 32] {
    let mut store = Store::open(installed::path(dir, 10)).unwrap();
    install_grant(&mut store, true);
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), REQUESTS_SOURCE.as_bytes().to_vec())].into(),
        lock: REQUESTS
            .compiled
            .updated_lock
            .to_json()
            .unwrap()
            .into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &REQUESTS.plan,
                entry: "main.tsx",
                export: "HarnessRequests",
                debug: Some(&REQUESTS.compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal: principal(),
        session_signing_key: principal().0,
        acts_for: false,
    };
    let target = core
        .instantiate(
            session,
            REQUESTS.plan.header.lineage,
            &Default::default(),
            false,
            9,
        )
        .unwrap();
    core.into_store().unwrap().park().unwrap();
    // Both issuers can write. The workers have access only by delegation.
    installed::writer(dir, 10, 4);
    *target.instance_id.as_bytes()
}

fn address(addr: SocketAddr, instance: [u8; 32], name: &str) -> Address {
    Address::new(
        commonfabric_core_address::parse_strict(&format!("cf://{addr}"))
            .unwrap()
            .authority()
            .clone(),
        Some(key(10).did().to_string()),
        Some(Entity::Row(instance)),
        vec![name.into()],
    )
    .unwrap()
}

async fn connect(dir: &Path, addr: SocketAddr, signer: u8, issuer: u8, readers: &[u8]) -> Client {
    let start = commonfabric_core_client::now() - 1000;
    let (chain, scope) = if issuer == signer {
        (vec![], None)
    } else {
        let link = Delegation::issue(
            &key(issuer),
            key(signer).did().clone(),
            Kind::ActsFor,
            Scope::ALL,
            start,
            Some(start + 120_000),
        )
        .unwrap();
        let mut reads = readers
            .iter()
            .map(|&n| key(n).did().clone())
            .collect::<Vec<_>>();
        reads.sort();
        let scope = Scope {
            reads: Some(reads),
            ..Scope::ALL
        };
        (vec![link], Some(scope))
    };
    Client::connect(
        &format!("ws://{addr}"),
        Arc::new(Credentials {
            signer: key(signer),
            chain,
            scope,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join(format!("journal-{issuer}-{signer}-{readers:?}"))),
        None,
    )
    .await
    .unwrap()
}

async fn call(client: &mut Client, addr: Address, args: Json, n: u8) -> Json {
    client
        .call(&addr, args, [n; 32], &mut |_| Ok(false))
        .await
        .unwrap()
}

fn fields(j: &Json) -> &serde_json::Map<String, Json> {
    j["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|v| v["fields"].as_object())
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_object()
        .unwrap()
}

fn home(dir: &Path) {
    use commonfabric_core_server::directory::system::HOME_ROOT;
    let plan = &HOME_ROOT.plan;
    installed::create(dir, 1, &key(1), plan);
    let mut store = Store::open(installed::path(dir, 1)).unwrap();
    for link in &HOME_ROOT.compiled.links {
        store
            .install_plan(&decode_executable(&link.plan_bytes).unwrap())
            .unwrap();
    }
    let modules = HOME_ROOT
        .request
        .modules
        .iter()
        .map(|(name, text)| (name.clone(), text.as_bytes().to_vec()))
        .collect();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules,
        lock: HOME_ROOT
            .compiled
            .updated_lock
            .to_json()
            .unwrap()
            .into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan,
                entry: "main.tsx",
                export: "Home",
                debug: Some(&HOME_ROOT.compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
}

fn install_work(dir: &Path, source: &str) -> (ExecutablePlan, String) {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let compilation = compile_in_process(&CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compilation
    else {
        panic!("{compilation:?}")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    installed::create(dir, 10, &key(1), &plan);
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    let mut store = Store::open(installed::path(dir, 10)).unwrap();
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: "main.ts",
                export: "Work",
                debug: Some(&compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
    (plan, compiled.updated_lock.lineage)
}

#[tokio::test]
async fn t_effect_21() {
    let source = r#"import { pattern, agent, once, handler, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State { topic:Default<string,"">; saved:Default<string,"">; tasks:Default<{text:string}[],[]> }
const set=handler<{text:string},State>(({text},s)=>{s.topic=text;});
const save=handler<{text:string},State>(({text},s)=>{s.saved=text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const saved=once(send,s.topic!==""?{text:s.topic}:undefined);
 const run=agent<{answer:string}>(s.topic!==""?{prompt:["Summarize",s.topic],inputs:{tasks:s.tasks},progress:true,ceiling:[]}:undefined);
 return {set:set(s),send,saved:s.saved,waiting:saved.pending,run};
});"#;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("public")).unwrap();
    let (plan, lineage) = install_work(dir, source);
    let instance = install_queue(dir);
    home(dir);
    let readers: &[u8] = &[];
    let stamp = IntegrityAtom::PolicyCertified {
        policy_id: "harness".into(),
        enforcer: None,
    };
    let spec = SinkSpec {
        repeatable: false,
        integrity: vec![stamp.clone()],
        response_confidentiality: readers
            .iter()
            .map(|&n| vec![Atom::User(key(n).did().to_string())])
            .collect(),
        ..spec()
    };
    let mut registry = Registry::default();
    registry
        .register_harness(
            spec.clone(),
            Harness {
                instance,
                workers: [installed::id(2), installed::id(3)].into(),
                max_lease_ms: 45_000,
            },
            vec![SinkBinding {
                plan: executable_hash(&plan).unwrap(),
                effect: *plan.effects.keys().next().unwrap(),
                name: "harness".into(),
                site: SITE,
                grant: GRANT,
                lifetime: std::time::Duration::from_secs(120),
                demand_installer: None,
            }],
        )
        .unwrap();
    let directory =
        Directory::with_effects(&dir.join("spaces"), Default::default(), Arc::new(registry))
            .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        dir.join("public"),
        Auth::new(key(99), Default::default())
            .unwrap()
            .with_system_patterns(),
        directory,
        Default::default(),
        async {
            let _ = done.await;
        },
    ));

    let mut owner = connect(dir, addr, 1, 1, readers).await;
    let mut worker = connect(dir, addr, 2, 1, readers).await;
    use commonfabric_core_server::directory::system::HOME_ROOT;
    let requests = address(addr, instance, "requests");
    let base = owner.home_address().unwrap();
    let slot = HOME_ROOT
        .compiled
        .updated_lock
        .principal_input("owner")
        .unwrap();
    for (n, target, lineage, bindings) in [
        (
            28,
            &base,
            &HOME_ROOT.compiled.updated_lock.lineage,
            json!({slot.to_string():key(1).did().as_str()}),
        ),
        (29, &requests, &lineage, json!({})),
    ] {
        let verb =
            commonfabric_core_client::at(target, Entity::SpaceInstance, vec!["instantiate".into()])
                .unwrap();
        let reply = call(
            &mut owner,
            verb,
            json!({"lineage":lineage,"bindings":bindings,"root":true}),
            n,
        )
        .await;
        assert_eq!(reply["status"], "committed", "{n} {reply}");
    }
    let view = |name: &str| {
        commonfabric_core_client::at(&requests, Entity::Root, vec![name.into()]).unwrap()
    };
    let run = view("run");
    let accepted = call(&mut owner, view("set"), json!({"text":"first"}), 30).await;
    assert_eq!(accepted["status"], "committed", "{accepted}");
    let pending = owner.read(&run, Read::default()).await.unwrap();
    assert_eq!(fields(&pending)["1"], true, "{pending}");
    let saved = owner.read(&view("saved"), Read::default()).await.unwrap();
    assert!(saved.to_string().contains("first"), "{saved}");
    let again = call(&mut owner, view("set"), json!({"text":"second"}), 31).await;
    assert_eq!(again["status"], "committed", "{again}");
    let saved = owner.read(&view("saved"), Read::default()).await.unwrap();
    assert!(saved.to_string().contains("first"), "{saved}");
    let queue = worker.read(&requests, Read::default()).await.unwrap();
    assert_eq!(queue["rows"].as_array().unwrap().len(), 1, "{queue}");
    let inputs: Json = serde_json::from_str(fields(&queue)["3"].as_str().unwrap()).unwrap();
    assert!(inputs["tasks"]["collection"].is_number());
    assert!(inputs["tasks"]["instance"].is_string());
    let id = fields(&queue)
        .values()
        .filter_map(Json::as_str)
        .find(|v| v.len() == 64)
        .unwrap();
    let notices = commonfabric_core_client::at(
        &owner.home_address().unwrap(),
        Entity::Root,
        vec!["agentNotices".into()],
    )
    .unwrap();
    let announcement = owner.read(&notices, Read::default()).await.unwrap();
    assert!(announcement.to_string().contains(id), "{announcement}");
    assert!(!announcement.to_string().contains("Summarize"));
    // Both signing keys are configured workers. Neither a chain for
    // another writer nor an unnecessarily broad read bound may claim it.
    for (signer, issuer, reads) in [(3, 4, &[][..]), (2, 1, &[1][..])] {
        let mut denied = connect(dir, addr, signer, issuer, reads).await;
        let result = call(
            &mut denied,
            address(addr, instance, "claim"),
            json!({"requestId":id,"leaseMs":30000}),
            40 + signer,
        )
        .await;
        assert!(
            matches!(result["status"].as_str(), Some("refused" | "rejected")),
            "{result}"
        );
        assert_eq!(
            result["class"],
            commonfabric_core_server::protocol::ReasonClass::Policy.name(),
            "{result}"
        );
    }
    let mut world = World::new(
        vec![
            calls("report_progress", json!({"message":"working"})),
            held(calls("submit_result", json!({"result":{"answer":"done"}}))),
            says("finished"),
        ],
        json!({}),
    );
    // The run must narrow this profile before claiming the public request.
    world.profile.ceiling.0.confidentiality = vec![vec![Atom::User(key(1).did().to_string())]];
    world.write_profiles();
    let path = world.place.home();
    let now = commonfabric_core_client::now();
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Kind::ActsFor,
        Scope::ALL,
        now - 1000,
        Some(now + 600_000),
    )
    .unwrap();
    fs::write(path.join("agent"), [2; 32]).unwrap();
    fs::write(path.join("link"), link.encode().unwrap()).unwrap();
    // The configured target is the Home root. Only its notice can locate
    // the request queue in the originating space.
    let target = commonfabric_core_client::at(&base, Entity::Root, vec![]).unwrap();
    world.configure(&json!({"requests":[{
        "home":true,"profile":"main","surface":"worker","progress_ms":50,
        "fabric":{"target":target.to_string(),"identity":path.join("agent"),
            "delegation":[path.join("link")],"deployment":key(99).did().as_str(),"journal":path.join("journal")}
    }]}));
    let mut command = world.command("serve");
    command.arg("--requests");
    let mut stream = owner.follow_handle(&run, Read::default()).await.unwrap();
    let serving = world.serve_command(command);
    use commonfabric_core_client::{TypedEdit, TypedValue as V};
    for expected in ["working", "done"] {
        timeout(LIMIT, async {
            loop {
                let delivery = stream.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten() {
                    let TypedEdit::Update(row) = edit else {
                        continue;
                    };
                    for field in row.fields {
                        let Some(V::Record(run)) = field.value else {
                            continue;
                        };
                        assert!(!run.contains_key(&0), "{run:?}");
                        let Some(V::Record(progress)) = run.get(&2) else {
                            continue;
                        };
                        assert_eq!(progress.get(&0), Some(&V::Text("working".into())));
                        assert_eq!(progress.get(&1), Some(&V::Number(1.)));
                        if expected == "working" {
                            assert_eq!(run.get(&1), Some(&V::Bool(true)));
                            return;
                        }
                        if let Some(V::Record(result)) = run.get(&3) {
                            assert_eq!(run.get(&1), Some(&V::Bool(false)));
                            assert_eq!(result.get(&0), Some(&V::Text("done".into())));
                            return;
                        }
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Missing {expected}"));
        if expected == "working" {
            world.gateway.release(1);
        }
    }
    let mut remaining = owner
        .follow_handle(&notices, Read::default())
        .await
        .unwrap();
    timeout(LIMIT, async {
        loop {
            let delivery = remaining.next().await.unwrap();
            for edit in delivery.changes.into_values().flatten() {
                if let TypedEdit::Update(row) = edit
                    && row.fields.iter().any(
                        |field| matches!(&field.value, Some(V::Array(rows)) if rows.is_empty()),
                    )
                {
                    return;
                }
            }
        }
    })
    .await
    .expect("completed request should leave Home");
    drop(remaining);
    drop(serving);
    drop((worker, owner));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn t_lang_30_task_keys_and_user_demand() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (_, lineage) = install_work(
        dir,
        r#"import { pattern, once, handler, type Default, type PerUser, type PatternState } from "@commonfabric/pattern-language";
interface State {
 tasks:Default<{text:string}[],[]>;
 version:Default<number,0>;
 recorded:Default<string,"">;
 seen:PerUser<Default<string,"">>;
}
const edit=handler<{version:number},State>(({version},s)=>{
 if(s.tasks.length<2) s.tasks.push({text:s.tasks.length===0?"a":"b"});
 s.version=version;
});
const save=handler<{text:string},State>(({text},s)=>{s.recorded=s.recorded+text;});
const remember=handler<{text:string},State>(({text},s)=>{s.seen=s.seen+text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const rememberTask=remember(s);
 return {
   edit:edit(s),send,rememberTask,recorded:s.recorded,seen:s.seen,
   tasks:s.tasks.map(task=>once(send,{text:task.text},s.version)),
   mine:once<PerUser<boolean>>(rememberTask,s.version>0?{text:"x"}:undefined,s.version)
 };
});"#,
    );
    installed::writer(dir, 10, 4);
    let (addr, stop, task) = installed::serve(dir).await;
    let mut ana = connect(dir, addr, 1, 1, &[]).await;
    let mut ben = connect(dir, addr, 4, 4, &[]).await;
    let base = address(addr, [0; 32], "tasks");
    let view =
        |name: &str| commonfabric_core_client::at(&base, Entity::Root, vec![name.into()]).unwrap();
    let instantiate =
        commonfabric_core_client::at(&base, Entity::SpaceInstance, vec!["instantiate".into()])
            .unwrap();
    let result = call(
        &mut ana,
        instantiate,
        json!({"lineage":lineage,"bindings":{},"root":true}),
        21,
    )
    .await;
    assert_eq!(result["status"], "committed", "{result}");
    for (n, version) in [(22, 1), (23, 1), (24, 1), (25, 2)] {
        let result = call(&mut ana, view("edit"), json!({"version":version}), n).await;
        assert_eq!(result["status"], "committed", "{result}");
        let records = ana.read(&view("recorded"), Read::default()).await.unwrap();
        let text = records["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|e| e["fields"].as_object())
            .unwrap()
            .values()
            .next()
            .unwrap()
            .as_str()
            .unwrap();
        for letter in ['a', 'b'] {
            let expected = if n == 22 && letter == 'b' { 0 } else { version };
            assert_eq!(text.matches(letter).count(), expected, "{records}");
        }
        let own = ana.read(&view("mine"), Read::default()).await.unwrap();
        assert_eq!(fields(&own)["2"], true, "{own}");
    }
    let first = ben.read(&view("mine"), Read::default()).await.unwrap();
    assert_eq!(fields(&first)["1"], true, "{first}");
    let again = ben.read(&view("mine"), Read::default()).await.unwrap();
    assert_eq!(fields(&again)["2"], true, "{again}");
    for (user, want) in [(&mut ana, "xx"), (&mut ben, "x")] {
        let seen = user.read(&view("seen"), Read::default()).await.unwrap();
        assert!(
            seen["edits"].as_array().unwrap().iter().any(|e| e["fields"]
                .as_object()
                .is_some_and(|f| f.values().any(|s| s == want))),
            "{seen}"
        );
    }
    drop((ana, ben));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
