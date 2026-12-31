//! Checks authenticated source delivery over TCP and durable saves through
//! the real space queue, compiler pool and SQLite writer.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/bundle.rs"]
mod bundle;
#[path = "support/compiler.rs"]
mod compiler;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{fs, path::Path, sync::Arc};

use commonfabric_core_abi::Core;
use commonfabric_core_abi::source::{self as crab, SaveResult, SourceMessage, SourceResult};
use commonfabric_core_compiler::{
    Analysis, CompileRequest, CompileResponse, CompiledPlan, Diagnostic, LockMode, PlanLock,
    SourceBundle, VERSION, emit::emit,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{
    auth::Auth,
    compile::{CompileConfig, CompileMode, CompilePool},
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    protocol::*,
    queue::{Space, SpaceConfig, SpaceCore},
    source::{NativeEmitter, PatternService, PlanEmitter, SaveError, other_compiler},
};
use commonfabric_core_store::{
    binding::{SourceBundleRecord, SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    schema::{RelationKey, Value as Stored},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_tungstenite::tungstenite::Message;

use bundle::singleton_inputs;
use socket::*;

fn bundle() -> SourceBundle {
    SourceBundle {
        entry: "main.ts".into(),
        modules: [
            (
                "main.ts".into(),
                "import \"./other.ts\";\r\nexport const x = 1;\r\n".into(),
            ),
            ("other.ts".into(), "// café".into()),
        ]
        .into(),
        lock: Some(PlanLock::new(hex(&[1; 32])).unwrap()),
    }
}

fn install_with_bundle(
    store: &mut Store,
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    bundle: &SourceBundle,
) -> SourceBundleRecord {
    let files = SourceFiles {
        entry: bundle.entry.clone(),
        modules: bundle
            .modules
            .iter()
            .map(|(k, v)| (k.clone(), v.as_bytes().to_vec()))
            .collect(),
        lock: bundle
            .lock
            .as_ref()
            .map(|l| l.to_json().unwrap().into_bytes())
            .unwrap_or_default(),
    };
    let record = files.record("compiler-1").unwrap();
    let item = SourcePlan {
        plan,
        entry: &files.entry,
        export: "default",
        debug: None,
    };
    store
        .install_plans_with_source(&[item], &record, Some(&files))
        .unwrap();
    record
}

async fn send(socket: &mut Socket, message: ClientMessage) {
    socket
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}

async fn window(socket: &mut Socket) -> ServerMessage {
    send(
        socket,
        ClientMessage::Window(WindowMessage {
            sub_id: 1,
            request_id: 43,
            window: ViewWindow {
                cursor: vec![],
                count: 5,
            },
        }),
    )
    .await;
    receive(socket).await
}

#[tokio::test]
async fn t_label_31_owner_can_fetch_saved_source_without_adding_cold_bytes() {
    timeout(LIMIT, source_visibility()).await.unwrap();
}

async fn source_visibility() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    let mut child = fixture::fixture();
    child.header.lineage = LineageId([2; 32]);
    let child_hash = executable_hash(&child).unwrap();
    let mut parent = plan.clone();
    parent.sub_plans.insert(
        SubPlanUseId(1),
        SubPlanUse {
            site: SiteId([21; 32]),
            target: SubPlanTarget::Plan { hash: child_hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let parent_hash = executable_hash(&parent).unwrap();
    for p in [&plan, &parent, &child] {
        let name = format!("{}.plan", hex(&executable_hash(p).unwrap().0));
        fs::write(root.join(name), encode_executable(p).unwrap()).unwrap();
    }
    let mut large = bundle();
    large.modules = (0..8)
        .map(|i| {
            let name = if i == 0 {
                "main.ts".into()
            } else {
                format!("m{i}.ts")
            };
            (name, format!("//{}", "x".repeat(65534)))
        })
        .collect();
    assert_eq!(
        large.modules.values().map(String::len).sum::<usize>(),
        512 * 1024
    );
    let mut source = None;
    for (n, p) in [(1, &plan), (2, &plan), (3, &parent)] {
        installed::synthetic(&root, n, p);
        let mut store = Store::open(installed::path(&root, n)).unwrap();
        if n == 1 {
            source = Some(install_with_bundle(&mut store, p, &large));
        }
        if n != 2 {
            install_with_bundle(&mut store, &child, &bundle());
        }
        store.park().unwrap();
    }
    let source = source.unwrap();
    let (addr, stop, task) = installed::serve(&root).await;
    let (mut a, first) = connect(addr, 1, hash, 1, true).await;
    let (mut b, plain) = connect(addr, 2, hash, 1, true).await;
    assert_eq!(first.dictionaries.plans, plain.dictionaries.plans);
    let first = ServerMessage::First(first).encode().unwrap();
    let plain = ServerMessage::First(plain).encode().unwrap();
    assert_eq!(first.len(), plain.len());
    let delta = window(&mut a).await;
    assert!(matches!(&delta, ServerMessage::Frame(frame) if frame.deltas.len() == 1));
    let delta = delta.encode().unwrap();
    let baseline = window(&mut b).await.encode().unwrap();
    assert_eq!(delta.len(), baseline.len());
    for bytes in [&first, &delta] {
        assert!(
            !bytes
                .windows(32)
                .any(|w| w == source.bundle_hash || w == [b'x'; 32])
        );
    }
    println!(
        "512 KiB source, first {}/{}, delta {}/{} bytes",
        first.len(),
        plain.len(),
        delta.len(),
        baseline.len()
    );

    let fetch = |n, hash: PlanHash| SourceMessage::FetchSource {
        request_id: 42,
        space: installed::id(n).to_vec(),
        plan_hash: hash.0,
    };
    assert!(
        matches!(exchange(&mut a,fetch(1,hash)).await, SourceMessage::SourceReply{result:SourceResult::Found{bundle_hash,..},..} if bundle_hash==source.bundle_hash)
    );
    assert!(matches!(
        exchange(&mut a, fetch(1, child_hash)).await,
        SourceMessage::SourceReply {
            result: SourceResult::Found { .. },
            ..
        }
    ));
    assert!(matches!(
        exchange(&mut b, fetch(2, hash)).await,
        SourceMessage::SourceReply {
            result: SourceResult::NoSource,
            ..
        }
    ));
    let (mut c, _) = connect(addr, 3, parent_hash, 1, true).await;
    assert!(matches!(
        exchange(&mut c, fetch(3, child_hash)).await,
        SourceMessage::SourceReply {
            result: SourceResult::Found { .. },
            ..
        }
    ));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

fn principal(n: u8) -> PrincipalId {
    PrincipalId(key(n).did().digest())
}

fn start(root: &Path) -> Space {
    start_with_assets(root, 7, PlanAssets::default())
}

fn start_with_assets(root: &Path, space: u8, assets: PlanAssets) -> Space {
    start_with_bootstrap(root, space, assets, Bootstrap::default())
}

fn start_with_bootstrap(root: &Path, space: u8, assets: PlanAssets, bootstrap: Bootstrap) -> Space {
    let path = if installed::path(root, space).exists() {
        installed::path(root, space)
    } else {
        root.join("space.sqlite")
    };
    {
        use commonfabric_core_store::members::{Role, Subject};
        let mut db = Store::open(&path).unwrap();
        if db.members().entries(principal(1)).unwrap().is_none() {
            db.set_member(Subject::Principal(principal(1)), Some(Role::Owner))
                .unwrap();
        }
    }
    Space::start(
        SpaceConfig {
            id: vec![space; 32],
            database: path,
            limits: Default::default(),
        },
        ExecSpaceCore::new(
            Arc::new(assets),
            vec![principal(1), principal(2)],
            bootstrap,
        ),
    )
    .unwrap()
}

fn request() -> CompileRequest {
    let bundle = bundle();
    CompileRequest {
        modules: bundle.modules,
        entry: bundle.entry,
        lock: bundle.lock,
        edits: Default::default(),
        lock_mode: LockMode::Check,
        limits: Default::default(),
    }
}

// Supply a versioned fixture for source-only modules to exercise succession.
struct FixtureEmitter(u8);

impl FixtureEmitter {
    fn version(&self) -> &str {
        if self.0 == 1 {
            "compiler-1"
        } else {
            "compiler-2"
        }
    }
}

impl PlanEmitter for FixtureEmitter {
    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        analysis: &Analysis,
        _: Option<Box<CompiledPlan>>,
    ) -> Result<Box<CompiledPlan>, Vec<Diagnostic>> {
        assert_eq!(std::thread::current().name(), Some("row-compile"));
        assert!(analysis.contains_key(&request.entry));
        let lock = request
            .lock
            .clone()
            .unwrap_or_else(|| PlanLock::new(lineage.into()).unwrap());
        let mut plan = fixture::fixture();
        if self.0 >= 2 {
            plan.constants[0] = Constant::Value {
                ty: fixture::INT,
                value: Literal::Int {
                    value: self.0.into(),
                },
            };
        }
        let mut artifact = emit(&plan).unwrap();
        if self.0 == 0 {
            plan.types.clear();
            artifact.bytes = encode_executable(&plan).unwrap();
            artifact.hash = executable_hash(&plan).unwrap();
        }
        let frame = encode_plan(&Plan {
            executable: plan,
            debug: Some(DebugInfo {
                compiler_version: self.version().into(),
                files: vec![],
                spans: vec![],
                diagnostics: vec![],
                author_names: Default::default(),
                influences: Default::default(),
            }),
        })
        .unwrap();
        Ok(Box::new(CompiledPlan {
            root: "entry#default".into(),
            links: vec![],
            plan_hash: artifact.hash.0,
            debug_frame: frame[artifact.bytes.len()..].to_vec(),
            plan_bytes: artifact.bytes,
            updated_lock: lock,
            diagnostics: vec![],
            flows: vec![],
        }))
    }
}

fn pool(mode: CompileMode) -> CompilePool {
    CompilePool::new(CompileConfig {
        mode,
        executable: (mode == CompileMode::Isolated).then(compiler::binary),
        ..Default::default()
    })
    .unwrap()
}

fn assert_install_receipt(store: &Store, outcome: &call::Outcome) {
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let head = snapshot.image_positions()?;
            let batch =
                commonfabric_core_store::log::read_batch(snapshot, head.generation, head.batch)?
                    .unwrap();
            let [event] = batch.events.as_slice() else {
                panic!("Expected one installation")
            };
            let commonfabric_core_store::log::EventOutcome::Accepted(digest) = &event.outcome
            else {
                panic!("Missing installation digest")
            };
            assert_eq!(digest.len(), 32);
            assert_eq!(
                *outcome,
                call::Outcome {
                    not_kept: vec![],
                    observation: None,
                    event: None,
                    request: None,
                    generation: head.generation,
                    disposition: Disposition::Committed {
                        positions: call::Positions {
                            space: head.space_position,
                            user: None
                        },
                        result: Shown::Value(Stored::Bytes(digest.clone())),
                        minted: vec![],
                    },
                }
            );
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn owner_save_and_explicit_recompile_share_one_bundle_across_parks() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let frame = request().encode().unwrap();
    let saved = service.save(principal(1), &frame).await.unwrap();
    assert_eq!(saved.source.bundle_hash, bundle().hash().unwrap());
    let hash = saved.source.plan_hash;
    space.shutdown().await.unwrap();

    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    assert_install_receipt(&store, &saved.outcome);
    let stored = store.source_bundle(hash).unwrap().unwrap();
    let stored_files = stored.files.clone().expect("file-backed manifest");
    assert_eq!(stored_files.entry, "main.ts");
    assert_eq!(
        stored_files
            .modules
            .into_iter()
            .map(|(k, v)| (k, String::from_utf8(v).unwrap()))
            .collect::<std::collections::BTreeMap<_, _>>(),
        bundle().modules
    );
    assert_eq!(stored.bundle_hash, saved.source.bundle_hash);
    assert_eq!(stored.entry, "main.ts");
    assert_eq!(stored.compiler_version, "compiler-1");
    assert_eq!(store.retained_plans().unwrap().len(), 1);
    store.park().unwrap();

    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(2))).unwrap();
    assert!(matches!(
        service.save(principal(2), &frame).await,
        Err(SaveError::Refused)
    ));
    assert!(matches!(
        service.recompile_plan(principal(2), hash).await,
        Err(SaveError::Refused)
    ));
    let upgraded = service.recompile_plan(principal(1), hash).await.unwrap();
    assert_eq!(upgraded.recompiled_from, Some(hash));
    assert_ne!(upgraded.source.plan_hash, hash);
    assert_eq!(upgraded.source.bundle_hash, saved.source.bundle_hash);
    assert_eq!(upgraded.lock, saved.lock);
    space.shutdown().await.unwrap();

    let store = Store::open(path).unwrap();
    assert_install_receipt(&store, &upgraded.outcome);
    let approvals =
        commonfabric_core_exec::space_instance::SpaceInstance::worker_approvals(&store).unwrap();
    assert_eq!(approvals.len(), 2);
    let (saved, approval) = &approvals[1];
    assert_eq!(approval.prior, Some(hash.0));
    assert_eq!(saved.actor, principal(1));
    assert_eq!(saved.plan_hash, upgraded.source.plan_hash);
    assert_eq!(approval.revision, 2);
    assert_eq!(store.source_bundle(hash).unwrap(), Some(stored.clone()));
    let successor = store
        .source_bundle(upgraded.source.plan_hash)
        .unwrap()
        .unwrap();
    assert_eq!(successor.compiler_version, "compiler-2");
    assert_eq!(successor.bytes, stored.bytes);
    assert_eq!(successor.bundle_hash, stored.bundle_hash);
    let plans = store.retained_plans().unwrap();
    assert_eq!(plans.len(), 2);
    // The first instance can select the successor after a cold reopen.
    let successor = plans
        .iter()
        .find(|p| executable_hash(p).unwrap() == upgraded.source.plan_hash)
        .unwrap();
    let asset = dir.path().join("successor.plan");
    fs::write(&asset, encode_executable(successor).unwrap()).unwrap();
    let assets = Arc::new(PlanAssets::load(&[asset]).unwrap());
    let mut store = store;
    ExecSpaceCore::new(assets, vec![principal(1)], Bootstrap::default())
        .open(&mut store)
        .unwrap();
    let empty = Arc::new(PlanAssets::default());
    assert!(
        ExecSpaceCore::new(empty, vec![principal(1)], Bootstrap::default())
            .open(&mut store)
            .is_err()
    );
}

#[tokio::test]
async fn no_source_diagnostics_and_invalid_executable_leave_the_store_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    store.install_plan(&plan).unwrap();
    store.park().unwrap();
    let space = start(dir.path());
    let pool = pool(CompileMode::InProcess);
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(0))).unwrap();
    assert!(matches!(
        service.recompile_plan(principal(2), hash).await,
        Err(SaveError::Refused)
    ));
    assert!(matches!(
        service.recompile_plan(principal(1), hash).await,
        Err(SaveError::NoSource)
    ));
    let native = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let module = compiler::request("export const x = 1;").encode().unwrap();
    assert!(matches!(
        native.save(principal(1), &module).await,
        Err(SaveError::Diagnostics(errors)) if errors.len() == 1
            && errors[0].file == "main.ts" && errors[0].rule == "PLAN-19"
    ));
    let bad = compiler::request("const =").encode().unwrap();
    assert!(
        matches!(service.save(principal(1), &bad).await, Err(SaveError::Diagnostics(errors)) if !errors.is_empty())
    );
    assert!(matches!(
        service
            .save(principal(1), &request().encode().unwrap())
            .await,
        Err(SaveError::InvalidOutput)
    ));
    space.shutdown().await.unwrap();
    let store = Store::open(path).unwrap();
    assert_eq!(store.retained_plans().unwrap(), vec![plan]);
    assert_eq!(store.source_bundle(hash).unwrap(), None);
}

#[tokio::test]
async fn locks_extend_every_reservation_even_after_a_plan_hash_change_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let mut input = request();
    let lock = input.lock.as_mut().unwrap();
    lock.relations.active.insert("items".into(), 1);
    let fields = lock.fields.entry(1).or_default();
    fields.active.insert("name".into(), 2);
    fields.retired.push(3);
    let initial = service
        .save(principal(1), &input.encode().unwrap())
        .await
        .unwrap();
    space.shutdown().await.unwrap();

    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(2))).unwrap();
    let mut next = input.clone();
    next.lock
        .as_mut()
        .unwrap()
        .views
        .active
        .insert("detail".into(), 4);
    let saved = service
        .save(principal(1), &next.encode().unwrap())
        .await
        .unwrap();
    assert_ne!(initial.source.plan_hash, saved.source.plan_hash);
    let mut replaced = next.clone();
    replaced
        .lock
        .as_mut()
        .unwrap()
        .fields
        .get_mut(&1)
        .unwrap()
        .active
        .insert("name".into(), 8);
    let mut reused = next.clone();
    reused
        .lock
        .as_mut()
        .unwrap()
        .fields
        .get_mut(&1)
        .unwrap()
        .retired
        .clear();
    reused
        .lock
        .as_mut()
        .unwrap()
        .handlers
        .active
        .insert("other".into(), 3);
    for invalid in [input, replaced, reused] {
        assert!(matches!(
            service.save(principal(1), &invalid.encode().unwrap()).await,
            Err(SaveError::LockConflict)
        ));
    }
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let stored = store
        .source_bundle(saved.source.plan_hash)
        .unwrap()
        .unwrap();
    assert_eq!(stored.bundle_hash, next.bundle_hash().unwrap());
}

#[tokio::test]
async fn recompilation_preserves_the_store_manifest_and_its_exact_lock_bytes() {
    use commonfabric_core_store::binding::{SourceFiles, SourcePlan};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    let bundle = bundle();
    let files = SourceFiles {
        entry: bundle.entry,
        modules: bundle
            .modules
            .into_iter()
            .map(|(k, v)| (k, v.into_bytes()))
            .collect(),
        lock: bundle.lock.unwrap().to_json().unwrap().into_bytes(),
    };
    let record = files.record("compiler-1").unwrap();
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &record,
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
    let space = start(dir.path());
    let pool = pool(CompileMode::InProcess);
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(2))).unwrap();
    let saved = service.recompile_plan(principal(1), hash).await.unwrap();
    assert_eq!(saved.source.bundle_hash, record.bundle_hash);
    space.shutdown().await.unwrap();
    let store = Store::open(path).unwrap();
    let source = store
        .source_bundle(saved.source.plan_hash)
        .unwrap()
        .unwrap();
    assert_eq!(source.files, Some(files));
    assert_eq!(source.bytes, record.bytes);
    assert_eq!(source.compiler_version, "compiler-2");
}

#[tokio::test]
async fn a_paused_recompile_leaves_the_writer_free_and_cannot_replace_a_newer_save() {
    use std::sync::{Mutex, mpsc};

    struct Paused {
        ready: Mutex<Option<oneshot::Sender<()>>>,
        resume: Mutex<mpsc::Receiver<()>>,
    }

    impl PlanEmitter for Paused {
        fn emit(
            &self,
            request: &CompileRequest,
            lineage: &str,
            analysis: &Analysis,
            executable: Option<Box<CompiledPlan>>,
        ) -> Result<Box<CompiledPlan>, Vec<Diagnostic>> {
            self.ready.lock().unwrap().take().unwrap().send(()).unwrap();
            self.resume.lock().unwrap().recv().unwrap();
            FixtureEmitter(2).emit(request, lineage, analysis, executable)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let space = start(dir.path());
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let saved = service
        .save(owner, &request().encode().unwrap())
        .await
        .unwrap();
    let (ready, started) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    let paused = PatternService::new(
        &space,
        &pool,
        Arc::new(Paused {
            ready: Mutex::new(Some(ready)),
            resume: Mutex::new(resume),
        }),
    )
    .unwrap();
    let mut update = request();
    update
        .modules
        .insert("other.ts".into(), "// updated".into());
    let (stale, latest) = tokio::join!(
        paused.recompile_plan(owner, saved.source.plan_hash),
        async {
            started.await.unwrap();
            let latest = timeout(LIMIT, service.save(owner, &update.encode().unwrap())).await;
            release.send(()).unwrap();
            latest.unwrap().unwrap()
        }
    );
    assert_eq!(latest.source.plan_hash, saved.source.plan_hash);
    assert!(matches!(stale, Err(SaveError::SourceChanged)));
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    assert_eq!(store.retained_plans().unwrap().len(), 1);
    let stored = store
        .source_bundle(saved.source.plan_hash)
        .unwrap()
        .unwrap();
    assert_eq!(stored.bundle_hash, update.bundle_hash().unwrap());
}

const WRITER_SOURCE: &str = r#"import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
        import {Heading} from "./heading";
        type Item = {title:string};
        type State = {title:Default<string,"Room">;items:TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">};
        const append = handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
        export const List = pattern((s:PatternState<State>)=>({
            [UI]:<section><Heading title={s.title}/><cf-submit-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Append" onSubmit={append(s)}/></section>
        }));"#;

fn writer_request(text: String, lock: Option<PlanLock>) -> CompileRequest {
    let heading = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
        export const Heading = pattern((s:PatternState<{title:string}>) => ({
            [UI]:<h1>{s.title}</h1>
        }));"#;
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), text),
            ("heading.tsx".into(), heading.into()),
        ]
        .into(),
        lock_mode: if lock.is_some() {
            LockMode::Update
        } else {
            LockMode::Init
        },
        lock,
        edits: Default::default(),
        limits: Default::default(),
    }
}

fn handler_only() -> String {
    WRITER_SOURCE
        .replace("type TrustedActionWrite", "type WriteAuthorizedBy")
        .replace(
            r#"TrustedActionWrite<Default<Item[],[]>,typeof append,"Append","Room">"#,
            "WriteAuthorizedBy<Default<Item[],[]>,typeof append>",
        )
        .replace(
            r#" data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Append""#,
            "",
        )
}

#[test]
fn immediate_apply_records_the_destination_pair_and_refuses_a_lost_gesture() {
    use commonfabric_core_exec::space_instance::{Genesis, Session, SpaceInstance, following};
    use commonfabric_core_store::{schema::outcome::Disposition, space::AdminChange};
    use commonfabric_core_verify::{
        InstalledPlan, upgrade::LockUpgradeInput, verify_plan, with_plan_imports,
    };

    let compile = |code, lock| {
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = commonfabric_core_compiler::compile_in_process(&writer_request(code, lock))
        else {
            panic!("Expected compiled list")
        };
        (
            decode_executable(&output.plan_bytes).unwrap(),
            output.updated_lock,
            output.links.into_iter().next().unwrap(),
        )
    };
    let (prior, lock, child) = compile(WRITER_SOURCE.into(), None);
    let (bad, bad_lock, _) = compile(handler_only(), Some(lock.clone()));
    let (next, next_lock, _) = compile(WRITER_SOURCE.replace("Append", "Post"), Some(lock.clone()));
    let dir = tempfile::tempdir().unwrap();
    let owner = principal(1);
    let mut store = SpaceInstance::create(
        Store::open(dir.path().join("apply.sqlite")).unwrap(),
        Genesis {
            space_id: [7; 32],
            first_owner: owner,
            root_lineage: None,
            created_at_ms: 1,
        },
        false,
    )
    .unwrap()
    .into_store()
    .unwrap();
    let hash = PlanHash(child.plan_hash);
    let installed = InstalledPlan::install(&child.plan_bytes, hash).unwrap();
    let mut imports = [(hash, installed)].into();
    with_plan_imports(&mut imports, || {
        for plan in [&bad, &next, &prior] {
            store.install_plan(plan).unwrap();
        }
    });
    // The child lives solely in the generation projection. Applying a
    // release has no ambient compiler import resolver.
    following::retain_imports(&mut store, vec![(hash, child.plan_bytes)]).unwrap();
    assert!(store.read(|s| s.plan_bytes(hash)).unwrap().is_none());
    let mut space = SpaceInstance::open(store, false).unwrap();
    let lineage = prior.header.lineage;
    let current = lock.upgrade_snapshot().unwrap();
    for (key, plan, lock) in [(1, &bad, &bad_lock), (2, &next, &next_lock)] {
        let candidate = lock.upgrade_snapshot().unwrap();
        let verified = with_plan_imports(&mut imports, || verify_plan(plan)).unwrap();
        let event = following::Event {
            session: Session {
                principal: owner,
                session_signing_key: owner.0,
                acts_for: false,
            },
            key: &[key; 16],
            now_ms: 100,
            permitted: true,
        };
        let outcome = space
            .apply(event, lineage, following::Apply::Release(1), |_, _| {
                Ok(following::Applied {
                    plan: &verified,
                    bundle: None,
                    locks: Some(LockUpgradeInput {
                        current: &current,
                        candidate: &candidate,
                    }),
                })
            })
            .unwrap();
        if key == 1 {
            assert!(matches!(outcome.disposition, Disposition::Refused { .. }));
            assert_eq!(
                space.running(lineage).unwrap().plan_hash,
                executable_hash(&prior).unwrap()
            );
        } else {
            assert!(matches!(outcome.disposition, Disposition::Committed { .. }));
        }
    }
    let records = space
        .store()
        .admin_changes(0)
        .unwrap()
        .into_iter()
        .filter_map(|(_, _, change)| match change {
            AdminChange::Install { writer_changes, .. } => writer_changes,
            _ => None,
        })
        .collect::<Vec<_>>();
    let expected = commonfabric_core_exec::upgrade::record_writer_changes(
        &commonfabric_core_verify::upgrade::writer_changes(&prior, &next),
    );
    assert_ne!(
        expected,
        commonfabric_core_exec::upgrade::record_writer_changes(&[])
    );
    assert_eq!(records, [expected]);
}

#[tokio::test]
async fn worker_returns_a_receipt_error_and_keeps_serving() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::kept::{Element, SaveReceipt};

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let broken = SaveReceipt::new(&Element {
        id: Id::from_bytes([8; 32]),
        position: 1,
        existence: 0,
        fields: [(7, Stored::Bytes(vec![0xff]))].into(),
        field_labels: Default::default(),
        text: Default::default(),
    })
    .unwrap();
    store.write(|w| broken.append(w)).unwrap();
    store.park().unwrap();
    let space = start(dir.path());
    let pool = pool(CompileMode::Isolated);
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let frame = request().encode().unwrap();
    assert!(matches!(
        service.save(principal(1), &frame).await,
        Err(SaveError::Store(_))
    ));
    assert!(matches!(
        service.save(principal(2), &frame).await,
        Err(SaveError::Refused)
    ));
    space.shutdown().await.unwrap();
}

#[tokio::test]
async fn worker_keeps_a_configured_predecessor_on_reopen() {
    use commonfabric_core_exec::space_instance::{Genesis, SpaceInstance};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let owner = principal(1);
    let prior = fixture::fixture();
    let hash = executable_hash(&prior).unwrap();
    let mut store = SpaceInstance::create(
        Store::open(&path).unwrap(),
        Genesis {
            space_id: [7; 32],
            first_owner: owner,
            root_lineage: None,
            created_at_ms: 1,
        },
        false,
    )
    .unwrap()
    .into_store()
    .unwrap();
    store.install_plan(&prior).unwrap();
    store.park().unwrap();
    let asset = dir.path().join("prior.plan");
    fs::write(&asset, encode_executable(&prior).unwrap()).unwrap();
    let space = start_with_assets(dir.path(), 7, PlanAssets::load(&[asset]).unwrap());
    let pool = pool(CompileMode::Isolated);
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(2))).unwrap();
    let update = service
        .save(owner, &request().encode().unwrap())
        .await
        .unwrap();
    space.shutdown().await.unwrap();
    let opened = SpaceInstance::open(Store::open(&path).unwrap(), false).unwrap();
    let current = opened.running(prior.header.lineage).unwrap();
    assert_eq!(current.revision, 2);
    assert_eq!(current.plan_hash, update.source.plan_hash);
    assert_eq!(opened.installations(owner).unwrap(), [(hash, current)]);
    assert_eq!(
        opened
            .save_approval(owner, current)
            .unwrap()
            .unwrap()
            .revision,
        2
    );

    // An earlier directory can have a managed save with no recorded
    // writer changes. Its history must not become a second prefix.
    use commonfabric_core_exec::space_instance::SPACE_LINEAGE;
    use commonfabric_core_ir::{bundle::content_hash, identity::Id};
    use commonfabric_core_store::kept::Definition;
    let mut store = opened.into_store().unwrap();
    let saves = Definition {
        key: RelationKey {
            lineage: SPACE_LINEAGE,
            relation: RelationId(1),
        },
        indexes: Default::default(),
    };
    let id = Id::from_bytes(content_hash(&current.position.to_le_bytes()));
    let mut row = store.read(|s| s.kept_get(&saves, id)).unwrap().unwrap();
    row.fields.remove(&7).unwrap();
    store.rebuild_kept(&saves, &[row]).unwrap();
    let updated = dir.path().join("current.plan");
    let bytes = store
        .read(|s| s.plan_bytes(current.plan_hash))
        .unwrap()
        .unwrap();
    fs::write(&updated, bytes).unwrap();
    store.park().unwrap();
    let space = start_with_assets(dir.path(), 7, PlanAssets::load(&[updated]).unwrap());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(3))).unwrap();
    let last = service
        .save(owner, &request().encode().unwrap())
        .await
        .unwrap();
    space.shutdown().await.unwrap();
    let opened = SpaceInstance::open(Store::open(&path).unwrap(), false).unwrap();
    let final_save = opened.running(prior.header.lineage).unwrap();
    assert_eq!(final_save.plan_hash, last.source.plan_hash);
    assert_eq!(final_save.revision, 3);
    assert_eq!(
        opened.installations(owner).unwrap(),
        [(hash, current), (current.plan_hash, final_save)]
    );
}

#[tokio::test]
async fn worker_counts_source_edits_and_records_only_admitted_pairs() {
    use commonfabric_core_exec::space_instance::SpaceInstance;
    use commonfabric_core_store::space::writer_audit::{WriterChanges, WriterGrant};

    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let code = WRITER_SOURCE;
    let frame = |text, lock| writer_request(text, lock).encode().unwrap();
    let first = service
        .save(owner, &frame(code.into(), None))
        .await
        .unwrap();
    let comment = service
        .save(
            owner,
            &frame(format!("{code}\n// Edit"), Some(first.lock.clone())),
        )
        .await
        .unwrap();
    assert_eq!(first.source.plan_hash, comment.source.plan_hash);
    assert_ne!(first.source.bundle_hash, comment.source.bundle_hash);
    let unprotected = handler_only();
    let refused = service
        .save(owner, &frame(unprotected, Some(comment.lock.clone())))
        .await;
    assert!(matches!(refused, Err(SaveError::Refused)), "{refused:?}");
    let changed = service
        .save(
            owner,
            &frame(code.replace("Append", "Post"), Some(comment.lock)),
        )
        .await
        .unwrap();
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let approvals = SpaceInstance::worker_approvals(&store).unwrap();
    assert_eq!(
        approvals
            .iter()
            .map(|(_, a)| a.revision)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let (saved, approval) = &approvals[2];
    assert_eq!(saved.plan_hash, changed.source.plan_hash);
    assert_eq!(approval.prior, Some(first.source.plan_hash.0));
    let WriterChanges::V1(edits) = &approval.changes;
    assert!(edits.iter().any(|edit| {
        matches!(&edit.before[..], [WriterGrant::Paired { action, .. }] if action == "Append")
            && matches!(&edit.after[..], [WriterGrant::Paired { action, .. }] if action == "Post")
    }));
}

#[tokio::test]
async fn only_the_owner_gets_source_notices_on_save_and_recompile() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let request = compiler::request(
        r#"import {handler,pattern,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Team=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"alice"}];
type State={gate:boolean; secret:Confidential<number,Team>; visible:number};
const run=handler<void,State>((_,s)=>{
    if(s.gate){if(s.secret>0)return;}
    s.visible=1;
});
export const App=pattern((s:PatternState<State>)=>({run:run(s)}));"#,
    );
    let frame = request.encode().unwrap();
    assert!(matches!(
        service.save(principal(2), &frame).await,
        Err(SaveError::Refused)
    ));
    let saved = service.save(principal(1), &frame).await.unwrap();
    let [notice] = saved.diagnostics.as_slice() else {
        panic!("expected one notice");
    };
    assert_eq!(notice.rule, "D18");
    assert_eq!(
        notice.severity,
        commonfabric_core_compiler::Severity::Notice
    );
    assert_eq!(notice.file, request.entry);
    assert_eq!(notice.line, 6);
    assert!(notice.message.contains("secret"));
    let hash = saved.source.plan_hash;
    assert!(matches!(
        service.recompile_plan(principal(2), hash).await,
        Err(SaveError::Refused)
    ));
    let again = service.recompile_plan(principal(1), hash).await.unwrap();
    assert_eq!(again.diagnostics, saved.diagnostics);
    assert_eq!(again.source, saved.source);
    space.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_save_adds_a_field_to_an_entity_that_other_entities_refer_to() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    // The fields of `Body`, an extra one of `Post`, and what a new row gives them.
    let frame = |[body, posted]: [&str; 2], [post, pinned]: [&str; 2], lock: Option<PlanLock>| {
        let source = format!(
            r#"import {{handler,pattern,type Default,type PatternState}} from "@commonfabric/pattern-language";
interface Body {{ {body} }}
interface Post {{ body?: Body; root?: Post; {post} }}
interface State {{ bodies: Default<Body[], []>; posts: Default<Post[], []> }}
const add = handler<{{text: string}}, State>(({{text}}, s) => {{
  s.bodies.push({{text, {posted}}});
  const body = s.bodies.at(-1);
  if (body === undefined) throw new Error("No body.");
  s.posts.push({{body, {pinned}}});
}});
export const Room = pattern((s: PatternState<State>) => ({{count: s.posts.length, add: add(s)}}));"#
        );
        let mut request = compiler::request(&source);
        if lock.is_some() {
            request.lock_mode = LockMode::Update;
        }
        request.lock = lock;
        request.encode().unwrap()
    };
    let first = service
        .save(owner, &frame(["text: string;", ""], ["", ""], None))
        .await
        .unwrap();

    // `Post` refers to `Body` and to itself. A new field without a value is
    // refused in either, as it is in an entity that nothing refers to.
    for (body, post) in [
        (["text: string; posted: number;", "posted: 1"], ["", ""]),
        (["text: string;", ""], ["pinned: boolean;", "pinned: true"]),
    ] {
        let refused = service
            .save(owner, &frame(body, post, Some(first.lock.clone())))
            .await;
        assert!(matches!(refused, Err(SaveError::Refused)), "{refused:?}");
    }
    // Both take an optional one, and a required field can become optional.
    let both = service
        .save(
            owner,
            &frame(
                ["text?: string; posted?: number;", "posted: 1"],
                ["pinned?: boolean;", "pinned: true"],
                Some(first.lock.clone()),
            ),
        )
        .await
        .unwrap();
    assert_ne!(both.source.plan_hash, first.source.plan_hash);
    space.shutdown().await.unwrap();
}

#[tokio::test]
async fn recompiling_with_another_compiler_replaces_the_plan_and_keeps_the_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let request = compiler::request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const App=pattern((s:PatternState<{title:string}>)=>({title:s.title,greeting:"hello"}));"#,
    );
    let saved = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    let lineage = &saved.lock.lineage;

    other_compiler::select(lineage, "other", |plan| {
        let before = plan.clone();
        for constant in &mut plan.constants {
            if let Constant::Value {
                value: Literal::String { value },
                ..
            } = constant
                && *value == "hello".into()
            {
                *value = "good day".into();
            }
        }
        assert_ne!(*plan, before);
    });
    let recompiled = service
        .recompile_plan(owner, saved.source.plan_hash)
        .await
        .unwrap();
    assert_eq!(recompiled.recompiled_from, Some(saved.source.plan_hash));
    assert_ne!(recompiled.source.plan_hash, saved.source.plan_hash);
    assert_eq!(recompiled.source.bundle_hash, saved.source.bundle_hash);
    assert_eq!(recompiled.lock, saved.lock);

    // The selection covers one lineage. A second pattern keeps its compiler.
    let unaffected = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    assert_ne!(unaffected.lock.lineage, *lineage);
    other_compiler::clear(lineage);
    space.shutdown().await.unwrap();

    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let version = |hash| store.source_bundle(hash).unwrap().unwrap().compiler_version;
    assert_eq!(version(recompiled.source.plan_hash), "other");
    assert_eq!(version(unaffected.source.plan_hash), VERSION.to_string());
}

#[tokio::test]
async fn recompiling_to_the_same_plan_replaces_the_version_in_its_record() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let request = compiler::request(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const App=pattern((s:PatternState<{title:string}>)=>({title:s.title}));"#,
    );
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let saved = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    space.shutdown().await.unwrap();
    let (hash, lineage) = (saved.source.plan_hash, &saved.lock.lineage);

    // Compilers from before the list of changes all wrote this version.
    let before = "0.0.0".to_string();
    other_compiler::select(lineage, &before, |_| {});
    for version in [before, VERSION.to_string()] {
        let space = start(dir.path());
        let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
        let recompiled = service.recompile_plan(owner, hash).await.unwrap();
        assert_eq!(recompiled.source.plan_hash, hash);
        space.shutdown().await.unwrap();
        let store = Store::open(dir.path().join("space.sqlite")).unwrap();
        let record = store.source_bundle(hash).unwrap().unwrap();
        assert_eq!(record.compiler_version, version);
        other_compiler::clear(lineage);
    }
}

/// A pattern whose policy releases what `tally` returns.
const APPROVED: &str = r#"import {type Confidential, exchangeRule, exchangeRules, pattern,
    type PatternState, type PolicyOf, THIS_POLICY} from "@commonfabric/pattern-language";
export const tally=(text:string):string=>text+"!";
export const release=exchangeRule({
    appliesTo:THIS_POLICY,
    pre:{integrity:[{type:"https://commonfabric.org/cfc/atom/TransformedBy",
        identity:{kind:"verified",moduleIdentity:THIS_POLICY.moduleIdentity,symbol:"tally"}}]},
    post:{dropClause:true}
});
export const rules=exchangeRules([release]);
type State={secret:Confidential<string,readonly [PolicyOf<typeof rules>]>};
export const App=pattern((s:PatternState<State>)=>({result:tally(s.secret)}));"#;

#[tokio::test]
async fn a_saved_pattern_has_evidence_for_its_approved_function_while_its_record_names_a_compiler()
{
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let request = compiler::request(APPROVED).encode().unwrap();
    let saved = service.save(owner, &request).await.unwrap();
    space.shutdown().await.unwrap();
    let (hash, lineage) = (saved.source.plan_hash, &saved.lock.lineage);
    let endorsed = || {
        let store = Store::open(dir.path().join("space.sqlite")).unwrap();
        PlanAssets::endorsed_for_testing_only(&store, hash).unwrap()
    };
    assert_eq!(endorsed(), ["tally"]);

    // The space opens again, and the record still names the compiler.
    start(dir.path()).shutdown().await.unwrap();
    assert_eq!(endorsed(), ["tally"]);

    // A compiler from before the list of changes names no single compiler.
    for (version, expected) in [("0.0.0", vec![]), (&*VERSION.to_string(), vec!["tally"])] {
        other_compiler::select(lineage, version, |_| {});
        let space = start(dir.path());
        let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
        let recompiled = service.recompile_plan(owner, hash).await.unwrap();
        assert_eq!(recompiled.source.plan_hash, hash);
        space.shutdown().await.unwrap();
        other_compiler::clear(lineage);
        assert_eq!(endorsed(), expected, "{version}");
    }
}

#[test]
fn a_plan_without_a_source_record_has_no_evidence_for_its_approved_function() {
    let dir = tempfile::tempdir().unwrap();
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = commonfabric_core_compiler::compile_in_process(&compiler::request(APPROVED))
    else {
        panic!("Cannot compile the pattern")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    assert!(!plan.interface.transformations.is_empty());
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    store.install_plan_with_source(&plan, None).unwrap();
    let hash = PlanHash(compiled.plan_hash);
    assert_eq!(
        PlanAssets::endorsed_for_testing_only(&store, hash).unwrap(),
        [""; 0]
    );
}

#[tokio::test]
async fn save_and_recompile_a_real_pattern_with_a_compiler_generated_lock() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let text = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), text.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let saved = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    assert!(!saved.lock.relations.active.is_empty());
    let again = service
        .recompile_plan(owner, saved.source.plan_hash)
        .await
        .unwrap();
    assert_eq!(again.source, saved.source);
    assert_eq!(again.lock, saved.lock);
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let stored = store
        .source_bundle(saved.source.plan_hash)
        .unwrap()
        .unwrap();
    let files = stored.files.expect("file-backed manifest");
    assert_eq!(stored.bundle_hash, saved.source.bundle_hash);
    assert_eq!(files.entry, request.entry);
    assert_eq!(
        files
            .modules
            .into_iter()
            .map(|(k, v)| (k, String::from_utf8(v).unwrap()))
            .collect::<std::collections::BTreeMap<_, _>>(),
        request.modules
    );
    assert_eq!(
        PlanLock::parse(std::str::from_utf8(&files.lock).unwrap()).unwrap(),
        saved.lock
    );
}

#[tokio::test]
async fn lunch_poll_survives_isolated_save_reopen_fetch_and_explicit_recompile() {
    survey(Survey::LunchPoll).await;
}

#[tokio::test]
async fn topics_survives_isolated_save_reopen_fetch_and_explicit_recompile() {
    survey(Survey::Topics).await;
}

#[derive(Clone, Copy)]
enum Survey {
    LunchPoll,
    Topics,
}

/// Installs an attested profile for each viewer so joining exercises the
/// principal floor on the selected reference.
fn poll_rows(compiled: &CompiledPlan, plan: &ExecutablePlan) -> serde_json::Value {
    let lock = &compiled.updated_lock;
    let user = lock.relations.active[&format!("{}/PerUser", compiled.root)];
    let selected = lock.fields[&user].active["profile"];
    let column = &plan.relations[&RelationId(user)].fields[&FieldId(selected)];
    let requirement = column.ty.requires_integrity.unwrap();
    let IntegrityExpr::Atom { atom } = &plan.policies[&requirement].integrity else {
        panic!("Expected a canonical profile requirement")
    };
    assert_eq!(atom.kind, atom_kind::REPRESENTS_PRINCIPAL);
    let profile = lock.relations.active[&format!("{}.people.profile/row", compiled.root)];
    let fields = &lock.fields[&profile].active;
    json!([
        {"relation": user, "fields": {selected.to_string(): {"row":profile}}, "attest":[selected]},
        {"relation":profile, "each_principal":true, "fields":{
            fields["principal"].to_string(): {"context":"principal"},
            fields["name"].to_string(): "Alice"
        }}
    ])
}

/// Saves the source with an isolated compiler, then restarts using its exact
/// executable and checks LABEL-96 through both source transports.
async fn survey(survey: Survey) {
    let (entry, source) = match survey {
        Survey::LunchPoll => (
            "main.tsx",
            include_str!("../../../../base/pattern-language/survey/lunch-poll/main.tsx"),
        ),
        Survey::Topics => (
            "ui.tsx",
            include_str!("../../../../base/pattern-language/survey/topics/ui.tsx"),
        ),
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = installed::path(&root, 7);
    let owner = principal(1);
    let pool = pool(CompileMode::Isolated);
    installed::create(&root, 7, &key(1), &fixture::fixture());
    let space = start(&root);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let request = CompileRequest {
        entry: entry.into(),
        modules: [(entry.into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let frame = request.encode().unwrap();
    let saved = service.save(owner, &frame).await.unwrap();
    let checked = CompileRequest {
        lock: Some(saved.lock.clone()),
        edits: Default::default(),
        lock_mode: LockMode::Check,
        ..request.clone()
    };
    let response = pool
        .submit(owner, &checked.encode().unwrap())
        .unwrap()
        .await
        .unwrap()
        .unwrap();
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = CompileResponse::decode(&response).unwrap()
    else {
        panic!("Expected a compiled survey")
    };
    assert_eq!(saved.source.plan_hash.0, compiled.plan_hash);
    assert_eq!(saved.lock, compiled.updated_lock);
    let hash = saved.source.plan_hash;
    space.shutdown().await.unwrap();

    let store = Store::open(&path).unwrap();
    let stored = store.source_bundle(hash).unwrap().unwrap();
    let files = SourceFiles {
        entry: request.entry.clone(),
        modules: request
            .modules
            .iter()
            .map(|(k, v)| (k.clone(), v.as_bytes().to_vec()))
            .collect(),
        lock: saved.lock.to_json().unwrap().into_bytes(),
    };
    let manifest = files.record(VERSION.to_string()).unwrap();
    assert_eq!(stored.files.as_ref(), Some(&files));
    assert_eq!(stored.bytes, manifest.bytes);
    assert_eq!(stored.bundle_hash, manifest.bundle_hash);
    assert_eq!(saved.source.bundle_hash, manifest.bundle_hash);
    let plans = store.retained_plans().unwrap();
    let [plan] = plans.as_slice() else {
        panic!("Expected one survey plan")
    };
    assert_eq!(
        commonfabric_core_verify::verify_plan(plan).unwrap().hash(),
        hash
    );
    store.park().unwrap();

    let inputs = singleton_inputs(&saved.lock);
    let ui = saved.lock.views.active[&format!("{}.[UI]", compiled.root)];
    let rows = match survey {
        Survey::LunchPoll => poll_rows(&compiled, plan),
        Survey::Topics => json!([]),
    };
    let bootstrap = json!({"inputs":inputs,"rows":rows});
    let asset = root.join(format!("{}.plan", hex(&hash.0)));
    fs::write(&asset, &compiled.plan_bytes).unwrap();
    installed::seed(
        &root,
        7,
        plan,
        PlanAssets::load(std::slice::from_ref(&asset)).unwrap(),
        &[1, 2],
        serde_json::from_value(bootstrap.clone()).unwrap(),
    );
    let (addr, stop, task) = installed::serve(&root).await;
    if let Survey::LunchPoll = survey {
        let (&options, _) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| o.name.current == commonfabric_core_ir::plan::Text::from("options"))
            .unwrap();
        let (_, first) = connect_view(addr, 7, hash, 1, false, options.0).await;
        // The named output ships its checked row binding. The UI below
        // ships the executable that renders the same installation.
        let binding = commonfabric_core_protocol::describe::row_binding(
            &first.dictionaries.identifiers,
            [first.sub_id].into_iter(),
            first.sub_id,
        )
        .unwrap()
        .unwrap();
        assert_eq!(binding.plan_hash, hash);
        assert_eq!(binding.view, options.0);
        assert_eq!(first.dictionaries.plans, 0u32.to_le_bytes());
    }
    let (mut viewer, first) = connect_view(addr, 7, hash, 1, false, ui).await;
    assert_plan(&first, &compiled);
    let fetch = SourceMessage::FetchSource {
        request_id: 27,
        space: installed::id(7).to_vec(),
        plan_hash: hash.0,
    };
    let mut unsubscribed = authenticate(addr, 7, 2).await;
    let expected = |seq| SourceMessage::SourceReply {
        seq,
        request_id: 27,
        plan_hash: hash.0,
        result: SourceResult::Found {
            bundle_hash: manifest.bundle_hash,
            bundle: crab::SourceBundle {
                entry: request.entry.clone(),
                modules: request.modules.clone(),
                lock: Some(files.lock.clone()),
            },
            compiler_version: manifest.compiler_version.clone(),
            declaration: Some(crab::Declaration {
                module: stored.entry.clone(),
                export: stored.export.clone(),
            }),
            debug: Some(compiled.debug_frame.clone()),
        },
    };
    assert_eq!(
        exchange(&mut unsubscribed, fetch.clone()).await,
        expected(1)
    );
    assert_eq!(exchange(&mut viewer, fetch).await, expected(first.seq + 1));
    // A fresh connection starts the browser delivery sequence at one.
    let (mut session, initial) = connect_view(addr, 7, hash, 1, true, ui).await;
    assert_plan(&initial, &compiled);
    click(&mut session, initial, survey).await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let space = start_with_bootstrap(
        &root,
        7,
        PlanAssets::load(&[asset]).unwrap(),
        serde_json::from_value(bootstrap).unwrap(),
    );
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let again = service.recompile_plan(owner, hash).await.unwrap();
    assert_eq!(again.recompiled_from, Some(hash));
    assert_eq!(again.source, saved.source);
    assert_eq!(again.lock, saved.lock);
    space.shutdown().await.unwrap();
    let store = Store::open(path).unwrap();
    assert_eq!(store.source_bundle(hash).unwrap(), Some(stored));
    let (suffix, field, expected) = match survey {
        Survey::LunchPoll => (".people", "joinedName", Stored::text(&"Alice".into())),
        Survey::Topics => ("/PerUser", "shown", Stored::number(100.)),
    };
    let relation = saved.lock.relations.active[&format!("{}{suffix}", compiled.root)];
    let field = saved.lock.fields[&relation].active[field];
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(relation),
    };
    let rows = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(key))
        .unwrap();
    assert!(
        rows.iter()
            .any(|row| row.fields.get(&field) == Some(&expected))
    );
    assert_eq!(store.retained_plans().unwrap(), plans);
}

/// Checks the single entry in the CRAB plan dictionary against the isolated
/// compiler's original executable, including its digest.
fn assert_plan(first: &FirstMessage, compiled: &CompiledPlan) {
    let plans = &first.dictionaries.plans;
    assert_eq!(plans[..4], 1u32.to_le_bytes());
    assert_eq!(plans[4..36], compiled.plan_hash);
    assert_eq!(
        plans[36..40],
        (compiled.plan_bytes.len() as u32).to_le_bytes()
    );
    assert_eq!(plans[40..], compiled.plan_bytes);
}

/// Renders through the browser ABI and sends the event it resolves for
/// Join poll (second conditional region) or Show More (eighth root binding).
async fn click(session: &mut Socket, first: FirstMessage, survey: Survey) {
    let mut core = Core::default();
    let delivered = core.deliver(&ServerMessage::First(first).encode().unwrap());
    assert!(delivered.starts_with(b"CRAB\x01\0"), "{delivered:?}");
    let mut gesture = b"CRAB\x01".to_vec();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    gesture.extend(now.to_le_bytes());
    // Delivery verifies the server paint and adopts the root as instance 1.
    let (region, binding) = match survey {
        Survey::LunchPoll => (Some(1u32), 0u32),
        Survey::Topics => (None, 7u32),
    };
    if region.is_some() {
        gesture.push(1);
    }
    gesture.push(0);
    gesture.extend(1u32.to_le_bytes());
    if let Some(region) = region {
        gesture.extend(region.to_le_bytes());
    }
    gesture.extend(binding.to_le_bytes());
    gesture.extend(5u32.to_le_bytes());
    gesture.extend("click".encode_utf16().flat_map(u16::to_le_bytes));
    gesture.extend([0; 16]);
    let reply = core.submit(&gesture);
    // Both bindings wait for confirmation. The successful reply has no
    // speculative templates or changes and one event on subscription 1.
    let payload = reply.strip_prefix(b"CRAB\x01\0").unwrap();
    assert_eq!(&payload[..8], &[0; 8]);
    assert_eq!(&payload[8..13], &[1, 1, 0, 0, 0]);
    let len = u32::from_le_bytes(payload[13..17].try_into().unwrap()) as usize;
    // It names no earlier event that it can run before, and no presence.
    assert_eq!(payload[17 + len..], [0; 8]);
    let message = ClientMessage::decode(&payload[17..17 + len]).unwrap();
    let ClientMessage::Event(event) = &message else {
        panic!()
    };
    let id = event.client_event_id.clone();
    send(session, message).await;
    let ServerMessage::Frame(frame) = receive(session).await else {
        panic!("Expected a frame for the UI click")
    };
    let [event] = frame.outcomes.as_slice() else {
        panic!("Expected one outcome")
    };
    assert_eq!(event.client_event_id, id);
    assert!(matches!(event.kind, Outcome::Committed { .. }), "{event:?}");
    assert!(!frame.deltas.is_empty());
    let delivered = core.deliver(&ServerMessage::Frame(frame).encode().unwrap());
    assert!(delivered.starts_with(b"CRAB\x01\0"), "{delivered:?}");
}

fn encode_source(request: &SourceMessage) -> Vec<u8> {
    use commonfabric_core_abi::administration::{Condition, Options};
    if let SourceMessage::SavePattern { lock_mode, .. } = request {
        let condition = if matches!(lock_mode, crab::LockMode::Check) {
            Condition::ExpectedRevision(1)
        } else {
            Condition::First
        };
        return request
            .encode_with(&Options {
                condition: Some(condition),
                ..Default::default()
            })
            .unwrap();
    }
    request.encode().unwrap()
}

async fn exchange(socket: &mut Socket, request: SourceMessage) -> SourceMessage {
    socket
        .send(Message::Binary(encode_source(&request).into()))
        .await
        .unwrap();
    let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
        panic!("Expected a CRAB source reply");
    };
    SourceMessage::decode(&bytes).unwrap()
}

// The policy starts with two durable positions followed by the clock.
// Normalize only the fixed-width clock field, even across a second boundary.
fn normalize_policy_time(policy: &mut [u8]) {
    policy[16..24].fill(0);
}

/// Locates the policy in this fixture's parameterless subscription.
fn normalize_first(mut first: FirstMessage, space: u8, hash: PlanHash) -> Vec<u8> {
    let ids = &mut first.dictionaries.identifiers;
    assert_eq!(ids[..4], 32u32.to_le_bytes());
    ids[4..36].fill(0);
    let units = u32::from_le_bytes(ids[36..40].try_into().unwrap()) as usize;
    let ids = &mut ids[40 + 2 * units..];
    assert_eq!(ids[..4], 32u32.to_le_bytes());
    assert_eq!(ids[4..36], installed::id(space));
    ids[4..36].fill(0);
    assert_eq!(ids[36..40], 32u32.to_le_bytes());
    assert_ne!(ids[40..72], hash.0);
    ids[40..72].fill(0);
    assert_eq!(ids[72..104], hash.0);
    assert_eq!(ids[104..108], fixture::VIEW.0.to_le_bytes());
    // No parameters or cursor, and a window count of ten.
    assert_eq!(ids[108..118], [0, 0, 0, 0, 0, 1, 10, 0, 0, 0]);
    normalize_policy_time(&mut ids[118..]);
    ServerMessage::First(first).encode().unwrap()
}

#[tokio::test]
async fn t_client_22_owner_fetch_survives_unsubscribe_and_shares_view_sequence() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let public = root.join("public");
        fs::create_dir(&public).unwrap();
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
            Prediction::ConfirmedOnly;
        let hash = executable_hash(&plan).unwrap();
        fs::write(
            root.join(format!("{}.plan", hex(&hash.0))),
            encode_executable(&plan).unwrap(),
        )
        .unwrap();
        let mut large = bundle();
        for i in 0..16 {
            let path = if i == 0 {
                "main.ts".into()
            } else {
                format!("part{i}.ts")
            };
            large
                .modules
                .insert(path, format!("//{}", "x".repeat(65534)));
        }
        large.modules.remove("other.ts");
        assert_eq!(
            large.modules.values().map(String::len).sum::<usize>(),
            1 << 20
        );
        let mut history = Vec::new();
        let mut source = None;

        for n in [1, 2] {
            installed::synthetic(&root, n, &plan);
            let path = installed::path(&root, n);
            let mut store = Store::open(&path).unwrap();
            if n == 1 {
                for value in [101, 102] {
                    let mut prior = plan.clone();
                    prior.constants[0] = Constant::Value {
                        ty: fixture::INT,
                        value: Literal::Int { value },
                    };
                    let record = install_with_bundle(&mut store, &prior, &bundle());
                    history.push(crab::Installation {
                        plan_hash: executable_hash(&prior).unwrap().0,
                        bundle_hash: record.bundle_hash,
                        same_bundle: value == 102,
                    });
                }
                source = Some(install_with_bundle(&mut store, &plan, &large));
            } else {
                store.install_plan_with_source(&plan, None).unwrap();
            }
            store.park().unwrap();
        }
        let source = source.unwrap();
        history.push(crab::Installation {
            plan_hash: hash.0,
            bundle_hash: source.bundle_hash,
            same_bundle: false,
        });
        let (addr, stop, task) = installed::serve(&root).await;
        let fetch = |space| SourceMessage::FetchSource {
            request_id: 47,
            space: installed::id(space).to_vec(),
            plan_hash: hash.0,
        };
        let reply = |seq, result| SourceMessage::SourceReply {
            seq,
            request_id: 47,
            plan_hash: hash.0,
            result,
        };
        let (mut viewer, first) = connect(addr, 1, hash, 1, true).await;
        let (mut plain, baseline) = connect(addr, 2, hash, 1, true).await;
        assert_eq!(first.seq, 1);
        // Compare every byte except the session ID, space ID and policy time.
        let first = normalize_first(first, 1, hash);
        let baseline = normalize_first(baseline, 2, hash);
        assert_eq!(first, baseline);
        let normalize_frame = |mut message: ServerMessage| {
            let ServerMessage::Frame(frame) = &mut message else {
                panic!("expected window frame");
            };
            let ids = &mut frame.dictionaries.identifiers;
            assert_eq!(ids[..4], 1u32.to_le_bytes()); // One policy.
            assert_eq!(ids[4..8], 1u32.to_le_bytes()); // Subscription ID.
            normalize_policy_time(&mut ids[8..]);
            message.encode().unwrap()
        };
        let frame = normalize_frame(window(&mut viewer).await);
        assert_eq!(frame, normalize_frame(window(&mut plain).await));
        for bytes in [&first, &frame] {
            assert!(
                !bytes
                    .windows(32)
                    .any(|w| w == source.bundle_hash || w == [b'x'; 32])
            );
        }
        assert_eq!(
            exchange(&mut viewer, fetch(1)).await,
            reply(
                3,
                SourceResult::FoundWithHistory {
                    history,
                    bundle_hash: source.bundle_hash,
                    bundle: crab::SourceBundle {
                        entry: source.entry.clone(),
                        modules: large.modules,
                        lock: Some(large.lock.unwrap().to_json().unwrap().into_bytes()),
                    },
                    compiler_version: source.compiler_version,
                    declaration: Some(crab::Declaration {
                        module: source.entry,
                        export: "default".into()
                    }),
                    debug: None,
                }
            )
        );
        assert!(matches!(window(&mut viewer).await, ServerMessage::Frame(frame) if frame.seq == 4));
        assert_eq!(
            exchange(&mut viewer, fetch(2)).await,
            reply(5, SourceResult::NoSource)
        );
        let mut other = authenticate(addr, 1, 2).await;
        assert_eq!(
            exchange(&mut other, fetch(1)).await,
            reply(1, SourceResult::Refused)
        );
        assert_eq!(
            exchange(&mut plain, fetch(2)).await,
            reply(3, SourceResult::NoSource)
        );
        send(
            &mut viewer,
            ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 }),
        )
        .await;
        assert!(matches!(
            exchange(&mut viewer, fetch(1)).await,
            SourceMessage::SourceReply {
                seq: 6,
                result: SourceResult::FoundWithHistory { .. },
                ..
            }
        ));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn t_life_14_websocket_save_checks_owner_and_expected_hash_before_install() {
    let executable = Some(compiler::binary());
    timeout(LIMIT, websocket_save(executable)).await.unwrap();
}

async fn websocket_save(executable: Option<std::path::PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    installed::synthetic(&root, 1, &plan);
    installed::writer(&root, 1, 2);
    let path = installed::path(&root, 1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let compile = CompileConfig {
        mode: CompileMode::Isolated,
        executable,
        per_minute: 5,
        ..Default::default()
    };
    let task = tokio::spawn(commonfabric_core_server::http::serve_directory(
        listener,
        public,
        Auth::new(key(99), Default::default()).unwrap(),
        root.join("spaces"),
        Default::default(),
        compile,
        async {
            let _ = done.await;
        },
    ));
    let text = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));"#;
    let save = |request_id, source: &str, expected_plan_hash| SourceMessage::SavePattern {
        request_id,
        space: installed::id(1).to_vec(),
        expected_plan_hash,
        lock_mode: crab::LockMode::Init,
        bundle: crab::SourceBundle {
            entry: "main.tsx".into(),
            lock: None,
            modules: [("main.tsx".into(), source.into())].into(),
        },
    };
    let mut other = authenticate(addr, 1, 2).await;
    assert_eq!(
        exchange(&mut other, save(21, text, None)).await,
        SourceMessage::SavePatternResult {
            seq: 1,
            request_id: 21,
            outcome: None,
            result: SaveResult::Refused,
        }
    );
    let (mut owner, _) = connect(addr, 1, hash, 1, true).await;
    assert!(
        matches!(exchange(&mut owner, save(22, "// line one\nconst =", None)).await,
            SourceMessage::SavePatternResult { seq: 2, request_id: 22, outcome: None, result: SaveResult::Rejected { diagnostics } } if diagnostics[0].line == 2 && diagnostics[0].file == "main.tsx")
    );
    let mismatch = exchange(
        &mut owner,
        save(23, &text.replace("title", "different"), Some([0; 32])),
    )
    .await;
    let SourceMessage::SavePatternResult {
        seq: 3,
        request_id: 23,
        outcome: None,
        result:
            SaveResult::Mismatch {
                plan_hash: declined,
                compiler_version,
                ..
            },
    } = mismatch
    else {
        panic!("{mismatch:?}")
    };
    assert_eq!(compiler_version, VERSION.to_string());
    let request = save(24, text, None);
    owner
        .send(Message::Binary(encode_source(&request).into()))
        .await
        .unwrap();
    send(
        &mut owner,
        ClientMessage::Window(WindowMessage {
            sub_id: 1,
            request_id: 43,
            window: ViewWindow {
                cursor: vec![],
                count: 5,
            },
        }),
    )
    .await;
    let mut frame_seq = None;
    let mut accepted = None;
    for _ in 0..2 {
        let bytes = owner.next().await.unwrap().unwrap().into_data();
        if let Ok(ServerMessage::Frame(frame)) = ServerMessage::decode(&bytes) {
            frame_seq = Some(frame.seq);
        } else {
            accepted = Some(SourceMessage::decode(&bytes).unwrap());
        }
    }
    let frame_seq = frame_seq.expect("expected window frame");
    let SourceMessage::SavePatternResult {
        seq: save_seq,
        request_id: 24,
        outcome: Some(installation),
        result: SaveResult::Accepted {
            plan_hash, lock, ..
        },
    } = accepted.expect("expected save result")
    else {
        panic!("unexpected source reply")
    };
    assert_eq!(installation.request, Some(24));
    assert!(matches!(&installation.disposition,
        commonfabric_core_abi::outcome::Disposition::Committed {
            result: commonfabric_core_abi::outcome::Shown::Value(Stored::Bytes(digest)),
            positions, minted,
        } if digest.len() == 32 && minted.is_empty() && positions.user.is_none()));
    assert_eq!([frame_seq.min(save_seq), frame_seq.max(save_seq)], [4, 5]);
    let mut checked = save(25, text, Some(plan_hash));
    if let SourceMessage::SavePattern {
        bundle, lock_mode, ..
    } = &mut checked
    {
        bundle.lock = Some(lock.clone());
        *lock_mode = crab::LockMode::Check;
    }
    assert!(
        matches!(exchange(&mut owner, checked).await, SourceMessage::SavePatternResult {
        seq: 6, request_id: 25, outcome: Some(_), result: SaveResult::Accepted { plan_hash: saved, .. }
    } if saved == plan_hash)
    );
    let linked = composites::mixed_board();
    let result = exchange(
        &mut owner,
        SourceMessage::SavePattern {
            request_id: 26,
            space: installed::id(1).to_vec(),
            expected_plan_hash: None,
            lock_mode: crab::LockMode::Init,
            bundle: crab::SourceBundle {
                entry: linked.entry,
                modules: linked.modules,
                lock: None,
            },
        },
    )
    .await;
    let SourceMessage::SavePatternResult {
        seq: 7,
        request_id: 26,
        outcome: Some(receipt),
        result:
            SaveResult::Accepted {
                plan_hash: board,
                sub_plan_hashes,
                ..
            },
    } = result
    else {
        panic!("{result:?}")
    };
    assert_eq!(receipt.request, Some(26));
    assert!(matches!(
        receipt.disposition,
        commonfabric_core_abi::outcome::Disposition::Committed { .. }
    ));
    assert_eq!(sub_plan_hashes.len(), 1);
    assert!(
        matches!(exchange(&mut owner, save(27, text, None)).await, SourceMessage::SavePatternResult {
        seq: 8, request_id: 27, outcome: None, result: SaveResult::Busy { retry_after_ms }
    } if retry_after_ms > 0)
    );
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store = Store::open(&path).unwrap();
    assert!(store.source_bundle(PlanHash(declined)).unwrap().is_none());
    let board = store.source_bundle(PlanHash(board)).unwrap().unwrap();
    let card = store
        .source_bundle(PlanHash(sub_plan_hashes[0]))
        .unwrap()
        .unwrap();
    assert_eq!(board.export, "MixedBoard");
    assert_eq!(card.export, "CardRow");
    assert_eq!(board.bundle_hash, card.bundle_hash);
    let saved = store.source_bundle(PlanHash(plan_hash)).unwrap().unwrap();
    let files = saved.files.expect("file-backed manifest");
    assert_eq!(
        std::str::from_utf8(&files.modules["main.tsx"]).unwrap(),
        text
    );
    assert_eq!(files.lock, lock);
    assert_eq!(saved.export, "App");
}

#[tokio::test]
async fn t_life_15_recompile_and_upgrade_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let space = start(dir.path());
    let compiler =
        |version| PatternService::new(&space, &pool, Arc::new(FixtureEmitter(version))).unwrap();
    let first = compiler(1)
        .save(owner, &request().encode().unwrap())
        .await
        .unwrap()
        .source;
    let second = compiler(2)
        .recompile_plan(owner, first.plan_hash)
        .await
        .unwrap()
        .source;
    let mut changed = request();
    changed
        .modules
        .insert("other.ts".into(), "// revised".into());
    let third = compiler(3)
        .save(owner, &changed.encode().unwrap())
        .await
        .unwrap()
        .source;
    space.shutdown().await.unwrap();

    assert_eq!(first.bundle_hash, second.bundle_hash);
    assert_ne!(second.bundle_hash, third.bundle_hash);
    start(dir.path()).shutdown().await.unwrap();

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.succession_history(first.lineage).unwrap(),
        [first, second, third].map(|p| (p.plan_hash, p.bundle_hash))
    );
}

#[path = "../../compiler/tests/fixtures/composites.rs"]
mod composites;

#[tokio::test]
async fn home_saves_and_fetches_imports() {
    composite(composites::home(), "Home", &["Item", "Summary"]).await;
}

#[tokio::test]
async fn fabrichat_saves_and_fetches_imports() {
    composite(composites::fabrichat(), "FabriChat", &["Bubble", "Thread"]).await;
}

#[tokio::test]
async fn mixed_list_saves_and_fetches_imports() {
    composite(
        composites::mixed_list(),
        "MixedList",
        &["NoteRow", "TaskRow"],
    )
    .await;
}

#[tokio::test]
async fn mixed_board_saves_and_fetches_shared_import_once() {
    composite(composites::mixed_board(), "MixedBoard", &["CardRow"]).await;
}

async fn composite(mut request: CompileRequest, name: &str, imports: &[&str]) {
    use commonfabric_core_store::sequencer::{BatchLimits, Sequencer};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = installed::path(&root, 7);
    let owner = principal(1);
    let pool = pool(CompileMode::Isolated);
    installed::create(&root, 7, &key(1), &fixture::fixture());
    let space = start(&root);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let saved = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    let hash = saved.source.plan_hash;
    assert_eq!(saved.sub_plan_hashes.len(), imports.len());
    request.lock = Some(saved.lock.clone());
    request.lock_mode = LockMode::Check;
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = commonfabric_core_compiler::compile_in_process(&request)
    else {
        panic!("checked compile")
    };
    assert_eq!(hash.0, compiled.plan_hash);
    assert_eq!(compiled.root, format!("entry#{name}"));
    assert_eq!(
        saved.sub_plan_hashes,
        compiled
            .links
            .iter()
            .map(|link| PlanHash(link.plan_hash))
            .collect::<Vec<_>>()
    );
    space.shutdown().await.unwrap();
    drop(pool);

    let store = Store::open(&path).unwrap();
    let plans = store.retained_plans().unwrap();
    assert_eq!(plans.len(), 1 + imports.len());
    assert_eq!(
        store.succession_history(saved.source.lineage).unwrap(),
        [(hash, saved.source.bundle_hash)]
    );
    let mut replica = Store::open(root.join("replica.sqlite")).unwrap();
    let mut replay = Sequencer::open(&mut replica, BatchLimits::default()).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let pos = snapshot.image_positions()?;
            assert_eq!(pos.batch, 1);
            let log =
                commonfabric_core_store::log::read_batch(snapshot, pos.generation, 1)?.unwrap();
            assert_eq!(log.events.len(), 1);
            assert_eq!(log.events[0].principal, owner.0);
            assert_eq!(log.events[0].plan_hash, hash.0);
            let report = replay.replay_source_batch(snapshot, pos.generation, 1)?;
            assert_eq!(report.accepted, 1);
            Ok(())
        })
        .unwrap();
    assert_eq!(replica.retained_plans().unwrap(), plans);
    let mut expected = Vec::new();
    for plan in &plans {
        let id = executable_hash(plan).unwrap();
        let bytes = encode_executable(plan).unwrap();
        let source = store.source_bundle(id).unwrap().unwrap();
        assert_eq!(replica.source_bundle(id).unwrap().as_ref(), Some(&source));
        assert_eq!(source.compiler_version, VERSION.to_string());
        assert_eq!(source.bundle_hash, saved.source.bundle_hash);
        let (module, export, debug) = if id == hash {
            ("main.tsx", name, &compiled.debug_frame)
        } else {
            let link = compiled
                .links
                .iter()
                .find(|link| link.plan_hash == id.0)
                .unwrap();
            let export = link.root.strip_prefix("library.tsx#").unwrap();
            assert!(imports.contains(&export));
            ("library.tsx", export, &link.debug_frame)
        };
        assert_eq!(source.entry, module);
        assert_eq!(source.export, export);
        assert!(!debug.is_empty());
        assert_eq!(source.debug.as_ref(), Some(debug));
        fs::write(root.join(format!("{}.plan", hex(&id.0))), bytes).unwrap();
        expected.push((id, source));
    }
    store.park().unwrap();

    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let assets = PlanAssets::catalog(&root, hash, &[]).unwrap();
    installed::seed(
        &root,
        7,
        &plan,
        assets,
        &[1, 2],
        Bootstrap {
            inputs: singleton_inputs(&saved.lock),
            ..Default::default()
        },
    );
    let (addr, stop, task) = installed::serve(&root).await;
    let view = saved.lock.views.active[&format!("entry#{name}.[UI]")];
    let (mut viewer, _) = connect_view(addr, 7, hash, 1, false, view).await;
    for (id, source) in expected {
        let response = exchange(
            &mut viewer,
            SourceMessage::FetchSource {
                request_id: 48,
                space: installed::id(7).to_vec(),
                plan_hash: id.0,
            },
        )
        .await;
        let SourceMessage::SourceReply {
            plan_hash,
            result:
                SourceResult::Found {
                    bundle_hash,
                    bundle,
                    declaration: Some(declaration),
                    compiler_version,
                    debug,
                },
            ..
        } = response
        else {
            panic!("fetch {response:?}")
        };
        assert_eq!(plan_hash, id.0);
        assert_eq!(bundle_hash, saved.source.bundle_hash);
        assert_eq!(bundle.modules, request.modules);
        assert_eq!(bundle.entry, request.entry);
        assert_eq!(
            bundle.lock,
            Some(saved.lock.to_json().unwrap().into_bytes())
        );
        assert_eq!(declaration.module, source.entry);
        assert_eq!(declaration.export, source.export);
        assert_eq!(debug, source.debug);
        assert_eq!(compiler_version, source.compiler_version);
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn independent_initial_label_saves_allocate_distinct_lineages() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let label = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const Label = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));"#;
    let mut lineages = std::collections::BTreeSet::new();
    for field in ["title", "other", "title"] {
        let input = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), label.replace("title", field))].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let saved = service.save(owner, &input.encode().unwrap()).await.unwrap();
        assert_eq!(saved.lock.lineage, hex(&saved.source.lineage.0));
        assert!(lineages.insert(saved.lock.lineage));
    }
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    assert_eq!(store.retained_plans().unwrap().len(), 3);
}

#[tokio::test]
async fn recompile_follows_the_root_declaration_through_a_reexport() {
    let dir = tempfile::tempdir().unwrap();
    let space = start(dir.path());
    let owner = principal(1);
    let pool = pool(CompileMode::InProcess);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let mut input = composites::home();
    input.entry = "entry.ts".into();
    input.modules.insert(
        input.entry.clone(),
        "export { Home as default } from './main';".into(),
    );
    let saved = service.save(owner, &input.encode().unwrap()).await.unwrap();
    let again = service
        .recompile_plan(owner, saved.source.plan_hash)
        .await
        .unwrap();
    assert_eq!(again.source, saved.source);
    assert_eq!(again.sub_plan_hashes, saved.sub_plan_hashes);
    assert!(matches!(
        service
            .recompile_plan(owner, saved.sub_plan_hashes[0])
            .await,
        Err(SaveError::InvalidSource)
    ));
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let root = store
        .source_bundle(saved.source.plan_hash)
        .unwrap()
        .unwrap();
    assert_eq!(root.entry, "main.tsx");
    assert_eq!(root.export, "Home");
    assert_eq!(root.files.unwrap().entry, "entry.ts");
}

#[tokio::test]
async fn invalid_linked_outputs_never_reach_the_event_log() {
    struct Corrupt(fn(&mut CompiledPlan));
    impl PlanEmitter for Corrupt {
        fn emit(
            &self,
            _: &CompileRequest,
            _: &str,
            _: &Analysis,
            compiled: Option<Box<CompiledPlan>>,
        ) -> Result<Box<CompiledPlan>, Vec<Diagnostic>> {
            let mut compiled = compiled.unwrap();
            self.0(&mut compiled);
            Ok(compiled)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let space = start(dir.path());
    let owner = principal(1);
    let pool = pool(CompileMode::InProcess);
    let frame = composites::home().encode().unwrap();
    for emitter in [
        Corrupt(|p| p.links.clear()),
        Corrupt(|p| p.links[0].plan_hash[0] ^= 1),
        Corrupt(|p| p.links[0].debug_frame[0] ^= 1),
        Corrupt(|p| p.links[0].root = "absent.ts#Item".into()),
    ] {
        let service = PatternService::new(&space, &pool, Arc::new(emitter)).unwrap();
        assert!(matches!(
            service.save(owner, &frame).await,
            Err(SaveError::InvalidOutput)
        ));
    }
    space.shutdown().await.unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    assert!(store.retained_plans().unwrap().is_empty());
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|s| Ok(s.image_positions()?.batch))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn oversize_save_leaves_the_space_writer_available() {
    let dir = tempfile::tempdir().unwrap();
    let owner = principal(1);
    Store::open(dir.path().join("space.sqlite"))
        .unwrap()
        .set_member(
            commonfabric_core_store::members::Subject::Principal(owner),
            Some(commonfabric_core_store::members::Role::Owner),
        )
        .unwrap();
    let space = Space::start(
        SpaceConfig {
            id: vec![7; 32],
            database: dir.path().join("space.sqlite"),
            limits: commonfabric_core_server::queue::Limits {
                max_sequencer_bytes: 32,
                ..Default::default()
            },
        },
        ExecSpaceCore::new(
            Arc::new(PlanAssets::default()),
            vec![owner],
            Bootstrap::default(),
        ),
    )
    .unwrap();
    let pool = pool(CompileMode::InProcess);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let frame = composites::home().encode().unwrap();
    assert!(matches!(
        service.save(owner, &frame).await,
        Err(SaveError::Compile(
            commonfabric_core_server::compile::CompileError::SizeLimit
        ))
    ));
    assert!(matches!(
        service.recompile_plan(owner, PlanHash([0; 32])).await,
        Err(SaveError::NoSource)
    ));
    space.shutdown().await.unwrap();
}

#[path = "support/nested.rs"]
mod nested;

#[tokio::test]
async fn bootstrap_advertises_the_entry_view_above_a_smaller_list_item() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let plan = nested::plan();
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    installed::synthetic(&root, 7, &plan);
    let (addr, stop, task) = installed::serve(&root).await;
    let (session, token) = open_engine(format!("ws://{addr}/ws"), 1).await;
    let (status, body) = get_with_bearer(
        addr,
        &format!("{}/api/bootstrap", installed::prefix(7)),
        Some(&hex(&token)),
    )
    .await;
    drop(session);
    assert_eq!(status, 200);
    let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["instances"][0]["rootViewId"], 99);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_worker_moves_a_created_card_with_its_page_and_explains_a_missing_input() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::instances::Instance;

    let page = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,UI} from "@commonfabric/pattern-language";
interface Bare {}
type Input = {title:Default<string,"first">};
export const Card = pattern<Input,{text:string; [UI]:JSX.Element}>((s:PatternState<Input>)=>({
    text:s.title, [UI]: <p>{s.title}</p>
}));
type Board = {cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const make = handler<void,Board>((_,s)=>{
    const piece:InstanceRef<Bare> = Card({});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    make:make(s), [UI]: <main>{s.cards.length}</main>
}));
"#;
    let frame = |text: &str, lock: Option<PlanLock>| {
        CompileRequest {
            entry: "page.tsx".into(),
            modules: [("page.tsx".into(), text.into())].into(),
            lock_mode: if lock.is_some() {
                LockMode::Update
            } else {
                LockMode::Init
            },
            lock,
            edits: Default::default(),
            limits: Default::default(),
        }
        .encode()
        .unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let first = service.save(owner, &frame(page, None)).await.unwrap();
    space.shutdown().await.unwrap();
    let [card] = first.sub_plan_hashes.as_slice() else {
        panic!("Expected the card")
    };
    let id = Id::from_bytes([9; 32]);
    let mut store = Store::open(&path).unwrap();
    let plan = store
        .retained_plans()
        .unwrap()
        .into_iter()
        .find(|p| executable_hash(p).unwrap() == *card)
        .unwrap();
    store
        .write(|w| {
            w.install_child(&plan)?;
            w.create_linked(
                Instance {
                    id,
                    plan: *card,
                    lineage: first.source.lineage,
                    owner: None,
                },
                &Default::default(),
            )
        })
        .unwrap();
    store.park().unwrap();

    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let changed = page.replace("<p>", "<p>Title ");
    let second = service
        .save(owner, &frame(&changed, Some(first.lock)))
        .await
        .unwrap();
    let [next] = second.sub_plan_hashes.as_slice() else {
        panic!("Expected the new card")
    };
    assert_ne!(card, next);
    let required = changed
        .replace(r#"Default<string,"first">"#, "string")
        .replace("Card({})", r#"Card({title:"new"})"#);
    let refused = service
        .save(owner, &frame(&required, Some(second.lock)))
        .await;
    let Err(SaveError::Diagnostics(items)) = refused else {
        panic!("{refused:?}")
    };
    assert!(
        items.iter().any(|item| item.message.contains("`Card`")
            && item
                .message
                .contains("`title` is now required and has no default")),
        "{items:?}"
    );
    space.shutdown().await.unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.read(|s| s.instance(id)).unwrap().unwrap().plan, *next);
    assert_eq!(
        store.active_plan(first.source.lineage).unwrap(),
        Some(second.source.plan_hash)
    );
}

#[tokio::test]
async fn five_linked_plans_serve_from_a_saved_space_and_a_fresh_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let main = r#"
import {pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
import {type Item, Heading, Detail, Badge, Footer} from './library';
interface List { items:Default<Item[],[]> }
export const ListView = pattern((s:PatternState<List>) => ({
    [UI]:<section>{s.items.map(item => <article>
        <Heading item={item}/><Detail item={item}/>
        <Badge item={item}/><Footer item={item}/>
    </article>)}</section>
}));
"#;
    let library = r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export interface Item { title:string }
export const Heading = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<h1>{s.item.title}</h1>
}));
export const Detail = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<p>{s.item.title}</p>
}));
export const Badge = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<strong>{s.item.title}</strong>
}));
export const Footer = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<span>{s.item.title}</span>
}));
"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), main.into()),
            ("library.tsx".into(), library.into()),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let owner = principal(1);
    let pool = pool(CompileMode::Isolated);
    installed::create(&root, 7, &key(1), &fixture::fixture());
    let space = start(&root);
    let service = PatternService::new(&space, &pool, Arc::new(NativeEmitter)).unwrap();
    let saved = service
        .save(owner, &request.encode().unwrap())
        .await
        .unwrap();
    space.shutdown().await.unwrap();
    let hash = saved.source.plan_hash;
    assert_eq!(saved.sub_plan_hashes.len(), 4);
    let db = Store::open(installed::path(&root, 7)).unwrap();
    let plans = db.retained_plans().unwrap();
    assert_eq!(plans.len(), 5);
    assert!(
        plans
            .iter()
            .all(|p| p.header.lineage == saved.source.lineage)
    );
    for plan in &plans {
        let id = executable_hash(plan).unwrap();
        fs::write(
            root.join(format!("{}.plan", hex(&id.0))),
            encode_executable(plan).unwrap(),
        )
        .unwrap();
    }
    db.park().unwrap();

    for (file, source) in &request.modules {
        fs::write(root.join(file), source).unwrap();
    }
    fs::write(root.join("saved.lock"), saved.lock.to_json().unwrap()).unwrap();
    let out = root.join("compiled");
    let compile = std::process::Command::new(compiler::binary())
        .arg("--compile")
        .arg(root.join(&request.entry))
        .arg("--check-lock")
        .arg(root.join("saved.lock"))
        .arg("--out-dir")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let view = saved.lock.views.active["entry#ListView.[UI]"];
    let relation = saved.lock.relations.active["entry#ListView.items"];
    let title = saved.lock.fields[&relation].active["title"];
    for (id, catalog) in [(7, &root), (8, &out)] {
        let assets = PlanAssets::catalog(catalog, hash, &[]).unwrap();
        let plan =
            decode_executable(&fs::read(root.join(format!("{}.plan", hex(&hash.0)))).unwrap())
                .unwrap();
        installed::seed(&root,id,&plan,assets,&[1],serde_json::from_value(json!({"inputs":singleton_inputs(&saved.lock), "rows":[{"relation":relation,"fields":{title.to_string():"Seeded"}}]})).unwrap());
        let (addr, stop, task) = installed::serve(&root).await;
        let (session, token) = open_engine(format!("ws://{addr}/ws"), 1).await;
        let (status, body) = get_with_bearer(
            addr,
            &format!("{}/api/bootstrap", installed::prefix(id)),
            Some(&hex(&token)),
        )
        .await;
        drop(session);
        assert_eq!(status, 200);
        let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let (mut socket, first) = connect_view(addr, id, hash, 1, true, view).await;
        assert_eq!(
            response["instances"],
            json!([{"planHash":hex(&hash.0),"instanceId":hex(&socket.instance),"rootViewId":view}])
        );
        let bytes = &first.dictionaries.plans;
        assert_eq!(&bytes[..4], &5u32.to_le_bytes());
        let mut remaining = &bytes[4..];
        let mut delivered = Vec::new();
        while !remaining.is_empty() {
            let len = u32::from_le_bytes(remaining[32..36].try_into().unwrap()) as usize;
            let (_, actual) = decode_hashed_executable(&remaining[36..36 + len]).unwrap();
            assert_eq!(&remaining[..32], &actual.0);
            delivered.push(actual);
            remaining = &remaining[36 + len..];
        }
        assert_eq!(delivered.pop(), Some(hash));
        delivered.sort();
        let mut children = saved.sub_plan_hashes.clone();
        children.sort();
        assert_eq!(delivered, children);
        let paint = Core::default().deliver(&ServerMessage::First(first).encode().unwrap());
        assert!(paint.starts_with(b"CRAB\x01\0"), "{paint:?}");
        socket.close(None).await.unwrap();
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn checked_frames_keep_two_private_editors_with_a_context_read() {
    use commonfabric_core_exec::{
        Datum, Value,
        client::{self, Event},
    };
    use commonfabric_core_kernel::LabelDictionary;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let source = r#"
import {pattern, handler, type PatternState, type Default, type PerSession, type Confidential, type CurrentPrincipal, UI} from '@commonfabric/pattern-language';
type Draft = PerSession<Confidential<Default<string,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>>;
interface Fields { left:Draft; right:Draft; items:Default<{text:string}[],[]> }
type Input = {detail:{value:string}};
const editLeft = handler<Input,Pick<Fields,"left">>(({detail},s)=>{s.left=detail.value;});
const editRight = handler<Input,Pick<Fields,"right">>(({detail},s)=>{s.right=detail.value;});
export const Form = pattern((s:PatternState<Fields>,{utcDay})=>({
    editLeft:editLeft(s), editRight:editRight(s),
    [UI]:<section><p>{utcDay} {s.items.length} {s.left + "/" + s.right}</p>
        <cf-input value={s.left} oncf-input={editLeft(s)}/>
        <cf-input value={s.right} oncf-input={editRight(s)}/>
    </section>
}));
"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let compiled = match commonfabric_core_compiler::compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => compiled,
        CompileResponse::Rejected(errors) => panic!("{errors:?}"),
        _ => panic!("missing plan"),
    };
    let (_, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let view = lock.views.active["entry#Form.[UI]"];
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        compiled.plan_bytes,
    )
    .unwrap();
    let plan =
        decode_executable(&fs::read(root.join(format!("{}.plan", hex(&hash.0)))).unwrap()).unwrap();
    installed::seed(
        &root,
        7,
        &plan,
        PlanAssets::catalog(&root, hash, &[]).unwrap(),
        &[1],
        Bootstrap {
            inputs: singleton_inputs(&lock),
            ..Default::default()
        },
    );
    let (addr, stop, task) = installed::serve(&root).await;
    let (mut socket, _) = connect_view(addr, 7, hash, 1, false, view).await;
    let relation = lock.relations.active["entry#Form/PerSession"];
    let partition = u32::from_le_bytes(principal(1).0[..4].try_into().unwrap()).max(1);
    let key = client::session_key(socket.instance, RelationId(relation), partition);
    for (id, name) in [(1, "left"), (2, "right")] {
        let mut event = Event {
            subscription: 1,
            id: vec![id],
            space: installed::id(7).to_vec(),
            instance: socket.instance.to_vec(),
            plan: hash,
            handler: client::views::REFRESH,
            target: Some(client::Target::Refresh),
            causes: Default::default(),
            session_values: Default::default(),
            spare_values: Default::default(),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            provenance: Default::default(),
            arguments: Default::default(),
            dependencies: vec![],
        };
        let field = FieldId(lock.fields[&relation].active[name]);
        event.session_values.fields.insert(
            (key.clone(), field),
            Datum::new(Value::Text(name.into()), LabelDictionary::new().public()),
        );
        socket
            .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
            .await
            .unwrap();
        let ServerMessage::Frame(frame) = receive(&mut socket).await else {
            panic!("expected frame")
        };
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{:?}",
            frame.outcomes
        );
        assert_eq!(frame.deltas.len(), 1);
        let expected = if id == 1 { "left/" } else { "left/right" };
        let bytes = expected
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(
            frame.deltas[0]
                .delta
                .windows(bytes.len())
                .any(|w| w == bytes)
        );
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn populated_private_view_refuses_a_visitor_without_closing_the_socket() {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{binding::Row, labels::LabelStore};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    installed::synthetic(&root, 7, &plan);
    installed::writer(&root, 7, 2);
    let db = installed::path(&root, 7);
    let mut store = Store::open(&db).unwrap();
    store.install_plan(&plan).unwrap();
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
    let indexes = store.indexes(relation).unwrap();
    let instance = store.configured_instance(plan.header.lineage).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            tx.intern_class(Label::default())?;
            let private = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(key(1).did().to_string())]],
                ..Default::default()
            })?;
            tx.upsert_row(
                relation,
                &Row {
                    id: [9; 32],
                    owner: *instance.as_bytes(),
                    partition: 0,
                    issuer: None,
                    expiry: None,
                    version: 0,
                    occurrence: None,
                    labels: Default::default(),
                    reference_labels: Default::default(),
                    field_labels: [(fixture::KEY.0, private)].into(),
                    fields: [(fixture::KEY.0, Stored::Int(42))].into(),
                    visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                },
            )?;
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(&root).await;
    let mut visitor = authenticate(addr, 7, 2).await;
    for request_id in [1, 2] {
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id,
            space: installed::id(7).to_vec(),
            instance: bootstrap(addr, &format!("/spaces/{}", hex(&[7; 32])), Some(hash))
                .await
                .to_vec(),
            view: fixture::VIEW.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: true,
            session_values: vec![],
        });
        visitor
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
        assert_eq!(
            receive(&mut visitor).await,
            ServerMessage::Refusal(RefusalMessage {
                seq: request_id.into(),
                sub_id: 1,
                request_id,
                reason: Refusal::Refused,
            })
        );
    }
    assert_eq!(
        get(
            addr,
            &format!("/spaces/{}/api/bootstrap", hex(&installed::id(7)))
        )
        .await
        .0,
        401
    );
    let (mut owner, _) = connect(addr, 7, hash, 1, true).await;
    owner.close(None).await.unwrap();
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn manifest_paths_and_executable_hashes_are_checked_before_installation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    let manifest = |file: &str| {
        let descriptor = json!({
            "root":{"plan":file, "planHash":hex(&hash.0)},
            "links":[]
        });
        fs::write(root.join("manifest.json"), descriptor.to_string()).unwrap();
    };
    let file = root.join("root.plan");
    let db = root.join("space.sqlite");
    fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
    manifest(file.to_str().unwrap());
    assert!(PlanAssets::catalog(&root, hash, &[]).is_err());
    assert!(!db.exists());
    manifest("root.plan");
    fs::write(&file, encode_executable(&nested::plan()).unwrap()).unwrap();
    assert!(PlanAssets::catalog(&root, hash, &[]).is_err());
    fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
    assert!(PlanAssets::catalog(&root, hash, &[]).is_ok());
}

#[tokio::test]
async fn every_current_owner_can_save_and_recompile_without_reconfiguring_the_worker() {
    use commonfabric_core_exec::roles::{Role, Subject};

    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let path = dir.path().join("space.sqlite");
    let first = principal(1);
    let second = principal(2);
    let mut store = Store::open(&path).unwrap();
    for actor in [first, second] {
        store
            .set_member(Subject::Principal(actor), Some(Role::Owner))
            .unwrap();
    }
    store.park().unwrap();

    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let frame = request().encode().unwrap();
    let saved = service.save(second, &frame).await.unwrap();
    let hash = saved.source.plan_hash;
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(2))).unwrap();
    let upgraded = service.recompile_plan(second, hash).await.unwrap();
    assert_eq!(upgraded.recompiled_from, Some(hash));
    space.shutdown().await.unwrap();

    let mut store = Store::open(&path).unwrap();
    store
        .set_member(Subject::Principal(first), Some(Role::Writer))
        .unwrap();
    store.park().unwrap();
    let space = start(dir.path());
    let service = PatternService::new(&space, &pool, Arc::new(FixtureEmitter(3))).unwrap();
    assert!(matches!(
        service.save(first, &frame).await,
        Err(SaveError::Refused)
    ));
    assert!(matches!(
        service.recompile_plan(first, hash).await,
        Err(SaveError::Refused)
    ));
    service
        .recompile_plan(second, upgraded.source.plan_hash)
        .await
        .unwrap();
    space.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_second_owner_can_fetch_and_save_only_in_the_space_that_admits_them() {
    use commonfabric_core_exec::roles::{Role, Subject};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    for n in 1..=3 {
        installed::synthetic(&root, n, &plan);
        let path = installed::path(&root, n);
        let mut store = Store::open(&path).unwrap();
        install_with_bundle(&mut store, &plan, &bundle());
        store
            .set_member(Subject::Principal(principal(1)), Some(Role::Owner))
            .unwrap();
        if n == 1 {
            store
                .set_member(Subject::Principal(principal(2)), Some(Role::Owner))
                .unwrap();
        } else if n == 2 {
            store
                .set_member(Subject::Everyone, Some(Role::Reader))
                .unwrap();
        }
        store.park().unwrap();
    }
    let (addr, stop, task) = installed::serve(&root).await;
    let save = |space| SourceMessage::SavePattern {
        request_id: 1,
        space: installed::id(space).to_vec(),
        expected_plan_hash: None,
        lock_mode: crab::LockMode::Init,
        bundle: crab::SourceBundle {
            entry: "main.tsx".into(),
            lock: None,
            modules: [(
                "main.tsx".into(),
                r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));"#
                    .into(),
            )]
            .into(),
        },
    };
    let (mut owner, _) = connect(addr, 1, hash, 2, true).await;
    let fetch = SourceMessage::FetchSource {
        request_id: 2,
        space: installed::id(1).to_vec(),
        plan_hash: hash.0,
    };
    assert!(matches!(
        exchange(&mut owner, fetch).await,
        SourceMessage::SourceReply {
            result: SourceResult::Found { .. },
            ..
        }
    ));
    let result = exchange(&mut owner, save(1)).await;
    assert!(
        matches!(
            result,
            SourceMessage::SavePatternResult {
                result: SaveResult::Accepted { .. },
                ..
            }
        ),
        "{result:?}"
    );
    let (mut reader, _) = connect(addr, 2, hash, 2, true).await;
    assert!(matches!(
        exchange(&mut reader, save(2)).await,
        SourceMessage::SavePatternResult {
            result: SaveResult::Refused,
            ..
        }
    ));
    send_event(&mut reader, 2, hash, b"reader").await;
    assert!(matches!(
        outcome(&mut reader, b"reader").await,
        Outcome::Refused { .. }
    ));
    let mut denied = authenticate(addr, 3, 2).await;
    assert!(matches!(
        exchange(&mut denied, save(3)).await,
        SourceMessage::SavePatternResult {
            result: SaveResult::Refused,
            ..
        }
    ));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

struct RootServer<'a> {
    addr: std::net::SocketAddr,
    root: &'a Path,
    pool: &'a CompilePool,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}
impl<'a> RootServer<'a> {
    async fn open(dir: &'a Path, pool: &'a CompilePool) -> Self {
        Self::with_plan(dir, pool, &fixture::fixture()).await
    }
    async fn with_plan(dir: &'a Path, pool: &'a CompilePool, plan: &ExecutablePlan) -> Self {
        if !installed::path(dir, 1).exists() {
            installed::synthetic(dir, 1, plan);
        }
        let (addr, stop, task) = installed::serve(dir).await;
        Self {
            addr,
            root: dir,
            pool,
            stop,
            task,
        }
    }
    async fn upgrade(self) -> (Self, PlanHash) {
        let (dir, pool) = (self.root, self.pool);
        self.close().await;
        let path = dir.join("original.plan");
        std::fs::write(&path, encode_executable(&fixture::fixture()).unwrap()).unwrap();
        let assets = Arc::new(PlanAssets::load(&[path]).unwrap());
        let space = Space::start(
            SpaceConfig {
                id: installed::id(1).to_vec(),
                database: installed::path(dir, 1),
                limits: Default::default(),
            },
            ExecSpaceCore::new(assets, vec![principal(1)], Bootstrap::default()),
        )
        .unwrap();
        let hash = PatternService::new(&space, pool, Arc::new(FixtureEmitter(2)))
            .unwrap()
            .save(principal(1), &request().encode().unwrap())
            .await
            .unwrap()
            .source
            .plan_hash;
        space.shutdown().await.unwrap();
        (Self::open(dir, pool).await, hash)
    }
    async fn close(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn t_addr_9_root_and_created_row_survive_upgrade_restore_and_a_second_deployment() {
    use commonfabric_core_exec::client;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::instances::{Instance, mint_instance};

    let dir = tempfile::tempdir().unwrap();
    let db = installed::path(dir.path(), 1);
    let backup = dir.path().join("backup.sqlite");
    let pool = pool(CompileMode::InProcess);
    let plan = fixture::fixture();
    let original = executable_hash(&plan).unwrap();
    let server = RootServer::open(dir.path(), &pool).await;
    let (mut socket, _) = connect_root(server.addr, original, 1).await;
    let root = Id::from_bytes(socket.instance);
    assert_ne!(root.as_bytes(), &original.0);
    send_event(&mut socket, 1, original, b"create").await;
    let Outcome::Committed { allocations } = outcome(&mut socket, b"create").await else {
        panic!("Expected a committed create")
    };
    let data = Id::from_bytes(allocations[44..].try_into().unwrap());
    assert_ne!(root, data);
    let canonical = [root, data].map(|id| id.to_string());
    for (name, id) in canonical.iter().zip([root, data]) {
        assert_eq!(name, &format!("cfrow1:{}", hex(id.as_bytes())));
        assert_eq!(name.parse::<Id>().unwrap(), id);
    }
    drop(socket);
    server.close().await;
    let mut store = Store::open(&db).unwrap();
    let second = mint_instance(
        &store.space_identity().unwrap(),
        0,
        SiteId(plan.header.lineage.0),
        1,
    );
    assert_ne!(root, second);
    assert_ne!(
        client::session_key(*root.as_bytes(), fixture::REL, 1),
        client::session_key(*second.as_bytes(), fixture::REL, 1)
    );
    store
        .write(|w| {
            w.create_instance(
                Instance {
                    id: second,
                    owner: None,
                    plan: original,
                    lineage: plan.header.lineage,
                },
                &Default::default(),
            )
        })
        .unwrap();
    store.park().unwrap();
    fs::copy(&db, &backup).unwrap();
    let check = |version| {
        let store = Store::open(&db).unwrap();
        store
            .reader()
            .unwrap()
            .read(|s| {
                let row = s.root_instance()?.unwrap();
                assert_eq!(row.plan, version);
                assert_eq!(s.instance(second)?.unwrap().plan, version);
                let key = RelationKey {
                    lineage: row.lineage,
                    relation: fixture::REL,
                };
                let created = s.get(key, data.as_bytes())?.unwrap();
                assert_eq!(
                    [row.id.to_string(), Id::from_bytes(created.id).to_string()],
                    canonical
                );
                Ok(())
            })
            .unwrap();
        store.park().unwrap();
    };
    check(original);
    let server = RootServer::open(dir.path(), &pool).await;
    let (server, upgraded) = server.upgrade().await;
    assert_ne!(upgraded, original);
    let (mut socket, first) = connect_root(server.addr, upgraded, 1).await;
    assert_eq!(&socket.instance, root.as_bytes());
    assert!(
        first
            .dictionaries
            .plans
            .windows(32)
            .any(|bytes| bytes == upgraded.0)
    );
    send_event(&mut socket, 1, upgraded, b"after").await;
    assert!(matches!(
        outcome(&mut socket, b"after").await,
        Outcome::Committed { .. }
    ));
    drop(socket);
    server.close().await;
    check(upgraded);
    let deployment = RootServer::open(dir.path(), &pool).await;
    let (socket, _) = connect_root(deployment.addr, upgraded, 1).await;
    assert_eq!(&socket.instance, root.as_bytes());
    drop(socket);
    deployment.close().await;
    check(upgraded);
    fs::copy(&backup, &db).unwrap();
    check(original);
    let restored = RootServer::open(dir.path(), &pool).await;
    let (socket, _) = connect_root(restored.addr, original, 1).await;
    assert_eq!(&socket.instance, root.as_bytes());
    drop(socket);
    restored.close().await;
    check(original);
}

#[tokio::test]
async fn a_browser_event_requires_the_version_that_supplied_its_handler() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let server = RootServer::open(dir.path(), &pool).await;
    let original = executable_hash(&fixture::fixture()).unwrap();
    let (mut socket, _) = connect_root(server.addr, original, 1).await;
    let event = browser_event(&socket, 1, original, b"version");
    let encoded = Core::encode_event(&event).unwrap();
    let ClientMessage::Event(mut request) = ClientMessage::decode(&encoded).unwrap() else {
        panic!("Expected a browser event")
    };
    assert_eq!(request.plan.take(), Some(original.0));
    socket
        .send(Message::Binary(
            ClientMessage::Event(request).encode().unwrap().into(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        outcome(&mut socket, b"version").await,
        Outcome::Refused { .. }
    ));
    socket.send(Message::Binary(encoded.into())).await.unwrap();
    assert!(matches!(
        outcome(&mut socket, b"version").await,
        Outcome::Committed { .. }
    ));
    drop(socket);
    server.close().await;
}

#[tokio::test]
async fn earlier_plan_with_unchanged_arguments_runs_once_on_the_upgraded_root() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let server = RootServer::open(dir.path(), &pool).await;
    let original = executable_hash(&fixture::fixture()).unwrap();
    let (socket, _) = connect_root(server.addr, original, 1).await;
    let old = socket.instance;
    drop(socket);
    let (server, upgraded) = server.upgrade().await;
    let (mut socket, _) = connect_root(server.addr, upgraded, 1).await;
    assert_eq!(old, socket.instance);
    assert_ne!(upgraded, original);
    assert_eq!(
        socket.instance,
        bootstrap(server.addr, "", Some(upgraded)).await
    );
    send_event(&mut socket, 1, PlanHash([0; 32]), b"unknown").await;
    assert_eq!(outcome(&mut socket, b"unknown").await, Outcome::PlanChanged);
    // FixtureEmitter changes a constant, leaving the verb contract intact.
    send_event(&mut socket, 1, original, b"stale").await;
    let first = outcome(&mut socket, b"stale").await;
    assert!(matches!(first, Outcome::Committed { .. }));
    send_event(&mut socket, 1, original, b"stale").await;
    assert_eq!(outcome(&mut socket, b"stale").await, first);
    let instance = socket.instance;
    let (mut socket, first) = subscription(
        socket,
        installed::id(1).to_vec(),
        instance.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    assert!(
        first
            .dictionaries
            .plans
            .windows(32)
            .any(|bytes| bytes == upgraded.0)
    );
    send_event(&mut socket, 1, upgraded, b"rebased").await;
    assert!(matches!(
        outcome(&mut socket, b"rebased").await,
        Outcome::Committed { .. }
    ));
    drop(socket);
    server.close().await;
    let store = Store::open(installed::path(dir.path(), 1)).unwrap();
    let key = RelationKey {
        lineage: fixture::fixture().header.lineage,
        relation: fixture::REL,
    };
    let rows = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(key))
        .unwrap();
    assert_eq!(rows.len(), 2, "each distinct event should create one row");
}

#[tokio::test]
async fn t_call_1_returns_the_new_row_and_replays_the_receipt_after_restart() {
    use fixture::{HANDLER, REF, ROW};
    for returns_row in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(CompileMode::InProcess);
        let mut plan = fixture::fixture();
        if returns_row {
            plan.types[6] = TypeDef::Signature {
                parameters: vec![ROW],
                result: REF,
            };
            plan.functions[1].body.exit = Exit::Return {
                value: Some(ValueId(1)),
            };
            plan.handlers.get_mut(&HANDLER).unwrap().result = REF;
            plan.interface.verbs.get_mut(&VerbId(0)).unwrap().result = REF;
        }
        let hash = executable_hash(&plan).unwrap();
        let mut original = None;
        for _ in 0..2 {
            let server = RootServer::with_plan(dir.path(), &pool, &plan).await;
            let (mut socket, _) = connect_root(server.addr, hash, 1).await;
            for _ in 0..2 {
                send_event(&mut socket, 1, hash, &[18; 16]).await;
                let ServerMessage::Frame(frame) = receive(&mut socket).await else {
                    panic!("expected frame")
                };
                let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
                    panic!("expected receipt")
                };
                assert_eq!(original.get_or_insert_with(|| receipt.clone()), receipt);
                assert_eq!(receipt.event.as_deref(), Some([18; 16].as_slice()));
                let Disposition::Committed {
                    result,
                    minted,
                    positions,
                } = &receipt.disposition
                else {
                    panic!("{receipt:?}")
                };
                assert_eq!(minted.len(), 1);
                assert_eq!(minted[0].site, [3; 32]);
                assert_eq!(minted[0].ordinal, 0);
                assert_eq!(
                    *result,
                    Shown::Value(if returns_row {
                        Stored::Ref(minted[0].id)
                    } else {
                        Stored::Unit
                    })
                );
                assert_eq!(positions.user, None);
                assert!(positions.space > 0);
            }
            drop(socket);
            server.close().await;
        }
        let store = Store::open(installed::path(dir.path(), 1)).unwrap();
        store
            .reader()
            .unwrap()
            .read(|s| {
                let rows = s.scan_relation(RelationKey {
                    lineage: plan.header.lineage,
                    relation: fixture::REL,
                })?;
                assert_eq!(rows.len(), 1);
                // Only delivery assigns the session's observation ID. The log
                // retains the label and reserves zero for its unbound ID.
                let mut receipt = original.unwrap();
                let observation = receipt.observation.as_mut().unwrap();
                assert_eq!(observation.id, 0x8000_0000);
                observation.id = 0;
                let head = s.image_positions()?;
                let batch =
                    commonfabric_core_store::log::read_batch(s, head.generation, head.batch)?
                        .unwrap();
                let [event] = batch.events.as_slice() else {
                    panic!("Expected one event in the creating batch")
                };
                // The log also keeps the place of the new row, which no answer
                // states (CLIENT-46).
                let mut logged = event.outcome.clone();
                if let commonfabric_core_store::log::EventOutcome::Invocation { receipt, .. } =
                    &mut logged
                    && let Disposition::Committed { minted, .. } = &mut receipt.disposition
                {
                    assert!(minted[0].place.take().is_some());
                }
                assert_eq!(
                    logged,
                    commonfabric_core_store::log::EventOutcome::Invocation {
                        receipt: receipt.clone(),
                        applied: true,
                    }
                );
                assert_eq!(batch.header.space_position, head.space_position);
                assert_eq!(receipt.generation, head.generation);
                let Disposition::Committed { minted, .. } = receipt.disposition else {
                    unreachable!()
                };
                assert_eq!(rows[0].id, minted[0].id);
                Ok(())
            })
            .unwrap();
        store.park().unwrap();
    }
}

#[tokio::test]
async fn t_call_8_rejections_leave_the_same_retry_key_available() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    let server = RootServer::with_plan(dir.path(), &pool, &plan).await;
    let (mut socket, _) = connect_root(server.addr, hash, 1).await;
    let id = [29; 16];
    for class in [ReasonClass::Invalid, ReasonClass::NotFound] {
        let mut event = browser_event(&socket, 1, hash, &id);
        if class == ReasonClass::Invalid {
            event.arguments.clear();
        } else {
            event.owning_row = Some([9; 32]);
        }
        socket
            .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
            .await
            .unwrap();
        let ServerMessage::Frame(frame) = receive(&mut socket).await else {
            panic!("Expected rejection")
        };
        assert_eq!(
            frame.replies[0].kind,
            Outcome::Rejected {
                reason: Reason::new(class)
            }
        );
    }
    send_event(&mut socket, 1, hash, &id).await;
    assert!(matches!(
        outcome(&mut socket, &id).await,
        Outcome::Committed { .. }
    ));
    drop(socket);
    server.close().await;
}

#[tokio::test]
async fn t_call_23_replays_a_refusal_instead_of_running_corrected_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::InProcess);
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    let id = [33; 16];
    let mut recorded = None;
    for first in [true, false] {
        let server = RootServer::with_plan(dir.path(), &pool, &plan).await;
        let (mut socket, _) = connect_root(server.addr, hash, 1).await;
        let event = browser_event(&socket, 1, hash, &id);
        let ClientMessage::Event(mut request) =
            ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap()
        else {
            panic!("Expected event")
        };
        if first {
            request.evidence = Some(vec![1]);
        }
        send(&mut socket, ClientMessage::Event(request)).await;
        let ServerMessage::Frame(frame) = receive(&mut socket).await else {
            panic!("Expected frame")
        };
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("Expected settled refusal")
        };
        assert_eq!(
            receipt.disposition,
            Disposition::Refused {
                reason: Reason::new(ReasonClass::Evidence)
            }
        );
        assert_eq!(recorded.get_or_insert_with(|| receipt.clone()), receipt);
        assert!(frame.deltas.is_empty());
        drop(socket);
        server.close().await;
    }
}

#[tokio::test]
async fn t_server_4_t_core_19_text_value_at_the_limit() {
    use commonfabric_core_exec::{Datum, Value};
    use commonfabric_core_kernel::LabelDictionary;

    let source = r#"
import {pattern,handler,UI,searchText,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item { body: string }
interface State { needle: Default<string, "quartz">; items: Default<Item[], []> }
const add = handler<{ text: string }, State>((event, s) => {
    s.items.push({ body: event.text });
});
export const Notes = pattern((s: PatternState<State>) => ({
    add: add(s),
    [UI]: <div>{searchText(s.items, s.needle, { fields: r => [r.body] })
        .slice(0, 10).map(hit => <p>{hit.row.body}</p>)}</div>
}));
"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let compiled = match commonfabric_core_compiler::compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan,
        CompileResponse::Rejected(errors) => panic!("{errors:?}"),
        _ => panic!("Expected a compiled pattern"),
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let view = lock.views.active["entry#Notes.[UI]"];
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        compiled.plan_bytes,
    )
    .unwrap();
    installed::create(root, 7, &key(1), &plan);
    // One commit may write `COMMIT_PAGES`. On small stores, give
    // the argument log, row blob and search postings 8 MiB in this test space.
    if i64::from(commonfabric_core_store::binding::COMMIT_PAGES) * 4096 < 8 * 1024 * 1024 {
        rusqlite::Connection::open(installed::path(root, 7))
            .unwrap()
            .execute_batch("PRAGMA journal_mode=DELETE; PRAGMA page_size=16384; VACUUM;")
            .unwrap();
    }
    installed::seed(
        root,
        7,
        &plan,
        PlanAssets::catalog(root, hash, &[]).unwrap(),
        &[1],
        Bootstrap {
            inputs: singleton_inputs(&lock),
            ..Default::default()
        },
    );
    let (addr, stop, task) = installed::serve(root).await;
    let (mut socket, _) = connect_view(addr, 7, hash, 1, false, view).await;
    let (&handler, def) = plan
        .handlers
        .iter()
        .find(|(_, h)| h.exported_verb.is_some())
        .unwrap();
    let TypeDef::Row { fields } = &plan.types[def.argument_row_type.0 as usize] else {
        panic!()
    };
    let field = fields.keys().next().unwrap().0;
    let body = format!("{} quartz.", "example ".repeat(1_048_576 / 8 - 1));
    assert_eq!(body.len(), 1_048_576);
    let event = |socket: &Socket, id, text: &str| {
        let mut event = browser_event(socket, 7, hash, &[id; 32]);
        event.handler = handler;
        event.arguments = [(
            field,
            Datum::new(Value::Text(text.into()), LabelDictionary::new().public()),
        )]
        .into();
        Core::encode_event(&event).unwrap()
    };
    let encoded = event(&socket, 1, &body);
    let ClientMessage::Event(mut oversized) = ClientMessage::decode(&encoded).unwrap() else {
        panic!()
    };
    assert!(
        oversized.arguments[13..]
            .iter()
            .copied()
            .eq(body.encode_utf16().flat_map(u16::to_le_bytes))
    );
    socket.send(Message::Binary(encoded.into())).await.unwrap();
    let ServerMessage::Frame(frame) = receive(&mut socket).await else {
        panic!()
    };
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{:?}",
        frame.outcomes
    );
    // Skip the field count and id. Compare the entire tagged UTF-16 value.
    let expected = oversized.arguments[8..].to_vec();
    let needle = expected.as_slice();
    assert!(
        frame
            .deltas
            .iter()
            .any(|d| d.delta.windows(needle.len()).any(|w| w == needle))
    );
    // Bypass the client-side check to exercise server admission.
    oversized.client_event_id = vec![2; 32];
    oversized.arguments[9..13].copy_from_slice(&1_048_577u32.to_le_bytes());
    oversized.arguments.extend(65u16.to_le_bytes());
    socket
        .send(Message::Binary(
            ClientMessage::Event(oversized).encode().unwrap().into(),
        ))
        .await
        .unwrap();
    let refusal = outcome(&mut socket, &[2; 32]).await;
    assert!(
        matches!(&refusal, Outcome::Refused { reason } if reason.class() == ReasonClass::Invalid),
        "{refusal:?}"
    );
    let follow = event(&socket, 3, "unrelated");
    socket.send(Message::Binary(follow.into())).await.unwrap();
    assert!(matches!(
        outcome(&mut socket, &[3; 32]).await,
        Outcome::Committed { .. }
    ));
    drop(socket);
    // A new subscription searches both rows. Only the last word matches.
    let (reader, first) = connect_view(addr, 7, hash, 1, true, view).await;
    let paint = first.changes.as_ref().unwrap();
    assert!(paint.windows(needle.len() - 1).any(|w| w == &needle[1..]));
    let other: Vec<_> = "unrelated"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(!paint.windows(other.len()).any(|w| w == other));
    let verified = Core::default().deliver(&ServerMessage::First(first).encode().unwrap());
    assert!(verified.starts_with(b"CRAB\x01\0"));
    drop(reader);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let db = rusqlite::Connection::open(installed::path(root, 7)).unwrap();
    assert!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM blobs WHERE bytes = ?)",
            [body.as_bytes()],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );
    drop(db);
    let store = Store::open(installed::path(root, 7)).unwrap();
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(lock.relations.active["entry#Notes.items"]),
    };
    let rows = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(key))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| {
        row.fields
            .values()
            .any(|v| matches!(v, Stored::Text(bytes) if bytes == body.as_bytes()))
    }));
}
