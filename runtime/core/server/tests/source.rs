//! Checks authenticated source delivery over TCP and durable saves through
//! the real space queue, compiler pool and SQLite writer.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/compiler.rs"]
mod compiler;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{fs, path::Path, sync::Arc};

use commonfabric_core_compiler::{
    Analysis, CompileRequest, Diagnostic, LockMode, PlanLock, SourceBundle,
    emit::{Artifact, emit},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{
    auth::Auth,
    compile::{CompileConfig, CompileMode, CompilePool},
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{PlanAssets, serve_multi},
    protocol::*,
    queue::{Space, SpaceConfig, SpaceCore},
    source::{PatternService, PlanEmitter, SaveError},
};
use commonfabric_core_store::{
    binding::{SourceBundleRecord, Store},
    events::PrincipalId,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_tungstenite::tungstenite::Message;

use socket::*;

fn bundle() -> SourceBundle {
    SourceBundle {
        entry: "main.ts".into(),
        modules: [
            ("main.ts".into(), "export const x = 1;\r\n".into()),
            ("other.ts".into(), "// café".into()),
        ]
        .into(),
        lock: Some(PlanLock::new(hex(&[1; 32])).unwrap()),
    }
}

fn record(bundle: &SourceBundle) -> SourceBundleRecord {
    SourceBundleRecord {
        bundle_hash: bundle.hash().unwrap(),
        bytes: bundle.encode().unwrap(),
        entry: bundle.entry.clone(),
        compiler_version: "compiler-1".into(),
    }
}

async fn token(socket: &mut Socket) -> String {
    socket
        .send(Message::Text("source-token".into()))
        .await
        .unwrap();
    socket
        .next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap()
        .to_string()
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
async fn t_label_31_source_requires_live_plan_delivery_and_adds_zero_cold_bytes() {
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
    let source = record(&large);
    let mut spaces = vec![];
    for (n, p) in [(1, &plan), (2, &plan), (3, &parent)] {
        let path = root.join(format!("{n}.sqlite"));
        let mut store = Store::open(&path).unwrap();
        store
            .install_plan_with_source(p, (n == 1).then_some(&source))
            .unwrap();
        if n != 2 {
            store
                .install_plan_with_source(&child, Some(&record(&bundle())))
                .unwrap();
        }
        store.park().unwrap();
        spaces.push(json!({"space_id":hex(&[n;32]),"sqlite_path":path,
            "plan_hash":hex(&executable_hash(p).unwrap().0)}));
    }
    let config = serde_json::from_value(json!({
        "spaces":spaces,"plans_dir":root,"workers":1,"readers":1,"idle_ms":0
    }))
    .unwrap();
    let auth = Auth::new(
        key(99).verifying_key(),
        [key(1).verifying_key(), key(2).verifying_key()],
        0,
        LIMIT,
        64,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve_multi(listener, public, auth, config, async {
        let _ = done.await;
    }));
    let path = |space, hash: PlanHash| {
        format!("/spaces/{}/api/source/{}", hex(&[space; 32]), hex(&hash.0))
    };
    let url = path(1, hash);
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

    let viewer = token(&mut a).await;
    let missing = token(&mut b).await;
    assert_eq!(get(addr, &url).await.0, 401);
    let (status, body) = get_with_bearer(addr, &url, Some(&viewer)).await;
    assert_eq!(status, 200);
    let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["modules"], json!(large.modules));
    assert_eq!(response["lock"], json!(large.lock));
    assert_eq!(response["entry"], "main.ts");
    assert_eq!(response["compiler_version"], "compiler-1");
    assert_eq!(response["bundle_hash"], hex(&source.bundle_hash));
    let (status, body) = get_with_bearer(addr, &path(2, hash), Some(&missing)).await;
    assert_eq!(status, 404);
    assert_eq!(body, br#"{"status":"no_source"}"#);

    let mut other = authenticate(addr, 1, 2).await;
    let other = token(&mut other).await;
    let refused = get_with_bearer(addr, &url, Some(&other)).await;
    assert_eq!(refused.0, 403);
    assert_eq!(
        get_with_bearer(addr, &path(1, PlanHash([99; 32])), Some(&other)).await,
        refused
    );
    assert_eq!(
        get_with_bearer(addr, &path(1, child_hash), Some(&viewer)).await,
        refused
    );
    assert_eq!(get_with_bearer(addr, &url, Some(&missing)).await, refused);
    send(
        &mut a,
        ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 }),
    )
    .await;
    assert!(matches!(window(&mut a).await, ServerMessage::Refusal(_)));
    assert_eq!(get_with_bearer(addr, &url, Some(&viewer)).await, refused);

    let mut cached = authenticate(addr, 3, 1).await;
    send(
        &mut cached,
        ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: vec![3; 32],
            instance: parent_hash.0.to_vec(),
            view: fixture::VIEW.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![parent_hash.0, child_hash.0, hash.0],
            positions: None,
            include_changes: false,
        }),
    )
    .await;
    assert!(matches!(
        receive(&mut cached).await,
        ServerMessage::First(_)
    ));
    let cached = token(&mut cached).await;
    assert_eq!(
        get_with_bearer(addr, &path(3, child_hash), Some(&cached))
            .await
            .0,
        200
    );
    assert_eq!(
        get_with_bearer(addr, &path(3, hash), Some(&cached)).await,
        refused
    );
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

fn principal(n: u8) -> PrincipalId {
    PrincipalId(key(n).verifying_key().to_bytes())
}

fn start(root: &Path) -> Space {
    let assets = Arc::new(PlanAssets::default());
    Space::start(
        SpaceConfig {
            id: vec![7; 32],
            database: root.join("space.sqlite"),
            limits: Default::default(),
        },
        ExecSpaceCore::new(
            assets,
            vec![principal(1), principal(2)],
            Bootstrap::default(),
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
        lock_mode: LockMode::Check,
        limits: Default::default(),
    }
}

// The Rust compiler produces analysis. Supply the browser fixture as the
// lowering stage and use the compiler crate's real emission and verifier.
struct FixtureEmitter(u8);

impl PlanEmitter for FixtureEmitter {
    fn version(&self) -> &str {
        if self.0 == 1 {
            "compiler-1"
        } else {
            "compiler-2"
        }
    }

    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        analysis: &Analysis,
    ) -> Result<(Artifact, PlanLock), Vec<Diagnostic>> {
        assert_eq!(std::thread::current().name(), Some("row-compile"));
        assert!(analysis.contains_key(&request.entry));
        let lock = request
            .lock
            .clone()
            .unwrap_or_else(|| PlanLock::new(lineage.into()).unwrap());
        let mut plan = fixture::fixture();
        if self.0 == 2 {
            plan.constants[0] = Constant::Value {
                ty: fixture::INT,
                value: Literal::Int { value: 2 },
            };
        }
        let mut artifact = emit(&plan).unwrap();
        if self.0 == 0 {
            plan.types.clear();
            artifact.bytes = encode_executable(&plan).unwrap();
            artifact.hash = executable_hash(&plan).unwrap();
        }
        Ok((artifact, lock))
    }
}

fn pool(mode: CompileMode) -> CompilePool {
    CompilePool::new(
        CompileConfig {
            mode,
            executable: (mode == CompileMode::Isolated).then(compiler::binary),
            ..Default::default()
        },
        [principal(1), principal(2)],
    )
    .unwrap()
}

#[tokio::test]
async fn owner_save_and_explicit_recompile_share_one_bundle_across_parks() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let frame = request().encode().unwrap();
    let saved = service.save(principal(1), &frame).await.unwrap();
    assert_eq!(saved.source.bundle_hash, bundle().hash().unwrap());
    let hash = saved.source.plan_hash;
    space.shutdown().await.unwrap();

    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let stored = store.source_bundle(hash).unwrap().unwrap();
    assert_eq!(stored.bytes, bundle().encode().unwrap());
    assert_eq!(stored.bundle_hash, saved.source.bundle_hash);
    assert_eq!(stored.entry, "main.ts");
    assert_eq!(stored.compiler_version, "compiler-1");
    assert_eq!(store.retained_plans().unwrap().len(), 1);
    store.park().unwrap();

    let space = start(dir.path());
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(2))).unwrap();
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
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(0))).unwrap();
    assert!(matches!(
        service.recompile_plan(principal(2), hash).await,
        Err(SaveError::Refused)
    ));
    assert!(matches!(
        service.recompile_plan(principal(1), hash).await,
        Err(SaveError::NoSource)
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
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(1))).unwrap();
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
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(2))).unwrap();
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
    let service =
        PatternService::new(&space, principal(1), &pool, Arc::new(FixtureEmitter(2))).unwrap();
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
        fn version(&self) -> &str {
            "compiler-2"
        }

        fn emit(
            &self,
            request: &CompileRequest,
            lineage: &str,
            analysis: &Analysis,
        ) -> Result<(Artifact, PlanLock), Vec<Diagnostic>> {
            self.ready.lock().unwrap().take().unwrap().send(()).unwrap();
            self.resume.lock().unwrap().recv().unwrap();
            FixtureEmitter(2).emit(request, lineage, analysis)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let space = start(dir.path());
    let pool = pool(CompileMode::InProcess);
    let owner = principal(1);
    let service = PatternService::new(&space, owner, &pool, Arc::new(FixtureEmitter(1))).unwrap();
    let saved = service
        .save(owner, &request().encode().unwrap())
        .await
        .unwrap();
    let (ready, started) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    let paused = PatternService::new(
        &space,
        owner,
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

/// Exercises the production TypeScript lowerer on a closed, single-module
/// fixture. No executable is supplied by the caller of the save service.
struct ReferenceCompiler;

impl PlanEmitter for ReferenceCompiler {
    fn version(&self) -> &str {
        "pattern-compiler"
    }

    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        _: &Analysis,
    ) -> Result<(Artifact, PlanLock), Vec<Diagnostic>> {
        assert_eq!(std::thread::current().name(), Some("row-compile"));
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("main.tsx");
        let lock = dir.path().join("main.lock");
        let plan = dir.path().join("main.plan");
        fs::write(&entry, &request.modules["main.tsx"]).unwrap();
        let mut command = std::process::Command::new("deno");
        command
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "run",
                "--frozen",
                "--allow-read",
                "--allow-env=TSC_*,NODE_INSPECTOR_IPC,VSCODE_INSPECTOR_OPTIONS,NODE_ENV",
            ])
            .arg(format!("--allow-write={}", dir.path().display()))
            .arg("base/pattern-compiler/src/cli/compile.ts")
            .arg(entry)
            .arg("--out-plan")
            .arg(&plan);
        if let Some(stored) = &request.lock {
            fs::write(&lock, stored.to_json().unwrap()).unwrap();
            command.arg("--lock");
        } else {
            command.arg("--init-lock");
        }
        let output = command.arg(&lock).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = fs::read(plan).unwrap();
        let hash = executable_hash(&decode_executable(&bytes).unwrap()).unwrap();
        let lock = PlanLock::parse(&fs::read_to_string(lock).unwrap()).unwrap();
        assert_eq!(lock.lineage, lineage);
        Ok((Artifact { bytes, hash }, lock))
    }
}

#[tokio::test]
async fn save_and_recompile_a_real_pattern_with_a_compiler_generated_lock() {
    let dir = tempfile::tempdir().unwrap();
    let pool = pool(CompileMode::Isolated);
    let space = start(dir.path());
    let owner = principal(1);
    let service = PatternService::new(&space, owner, &pool, Arc::new(ReferenceCompiler)).unwrap();
    let text = r#"import {pattern, UI} from "@commonfabric/pattern-language";
export const App = pattern<{title: string}>(s => ({[UI]: <div>{s.title}</div>}));"#;
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), text.into())].into(),
        lock: None,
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
    let bundle = SourceBundle::decode(&stored.bytes, saved.source.bundle_hash).unwrap();
    assert_eq!(bundle.modules, request.modules);
    assert_eq!(bundle.lock, Some(saved.lock));
}
