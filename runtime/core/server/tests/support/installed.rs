//! Hand-authored executable vectors do not have a pattern-language source.
//! Sign their genesis, import the verified plan while stopped and instantiate
//! it through the core. No listener receives a plan path or principal list.

use commonfabric_core_abi::space::{CreateResult, Genesis};
use commonfabric_core_exec::space_instance::{PrincipalId, Session, SpaceInstance};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::ExecutablePlan;
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::{
    auth::hex,
    directory::{CreationPolicy, Directory},
};
use commonfabric_core_store::binding::Store;
use std::path::{Path, PathBuf};

pub fn id(n: u8) -> [u8; 32] {
    SigningKey::from_seed(&[n; 32]).did().digest()
}
pub fn path(dir: &Path, n: u8) -> PathBuf {
    sharded_path(&dir.join("spaces/data"), id(n)).join("space.sqlite")
}
/// Reads the position of a space from its file, also while a server has it
/// open. No message tells a client a position (CLIENT-15).
pub fn position(database: &Path) -> u64 {
    counter(database, "space_position")
}
/// Reads the number of the last batch, from which a branch can start. A batch
/// that changes no row of the space leaves the position as it was.
pub fn batch(database: &Path) -> u64 {
    counter(database, "batch")
}
fn counter(database: &Path, name: &str) -> u64 {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(database, flags).unwrap();
    let value = db.query_row("SELECT v FROM meta WHERE k = ?", [name], |row| row.get(0));
    // A space without a write has no counter yet.
    let value: Option<[u8; 8]> = rusqlite::OptionalExtension::optional(value).unwrap();
    value.map_or(0, u64::from_le_bytes)
}
pub fn prefix(n: u8) -> String {
    format!("/spaces/{}", hex(&id(n)))
}
pub fn create(dir: &Path, n: u8, owner: &SigningKey, p: &ExecutablePlan) {
    let file = path(dir, n);
    let principal = PrincipalId(owner.did().digest());
    let lineage = p.header.lineage;
    if !file.exists() {
        let signing = SigningKey::from_seed(&[n; 32]);
        let mut genesis = Genesis {
            space_id: id(n),
            first_owner: principal.0,
            root: Some(lineage),
            created_at_ms: 7,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&signing).unwrap();
        let settings = CreationPolicy {
            creators: [(owner.did().to_string(), 256)].into(),
            ..Default::default()
        };
        let directory = Directory::open(&dir.join("spaces"), settings).unwrap();
        assert!(matches!(
            directory.create(principal, &genesis).unwrap(),
            CreateResult::Created { .. }
        ));
    }
}
pub fn root(dir: &Path, n: u8, owner: &SigningKey, p: &ExecutablePlan) -> [u8; 32] {
    create(dir, n, owner, p);
    let principal = PrincipalId(owner.did().digest());
    let lineage = p.header.lineage;
    let mut store = Store::open(path(dir, n)).unwrap();
    if let Some(row) = store.reader().unwrap().read(|s| s.root_instance()).unwrap() {
        return *row.id.as_bytes();
    }
    store.install_plan(p).unwrap();
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal,
        session_signing_key: principal.0,
        acts_for: false,
    };
    let root = core
        .instantiate(session, lineage, &Default::default(), true, 8)
        .unwrap();
    *root.instance_id.as_bytes()
}

pub fn writer(dir: &Path, n: u8, signer: u8) {
    use commonfabric_core_store::members::{Role, Subject};
    let mut db = Store::open(path(dir, n)).unwrap();
    db.set_member(
        Subject::Principal(PrincipalId(id(signer))),
        Some(Role::Writer),
    )
    .unwrap();
}

use commonfabric_core_server::{
    auth::Auth,
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{PlanAssets, serve_directory},
    queue::SpaceCore,
};
use std::fs;
pub async fn serve(
    root: &Path,
) -> (
    std::net::SocketAddr,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
) {
    fs::create_dir_all(root.join("spaces")).unwrap();
    fs::write(
        root.join("spaces/parking.json"),
        r#"{"idle_ms":0,"sweep_ms":10}"#,
    )
    .unwrap();
    serve_with_policy(root, Default::default()).await
}

pub async fn serve_with_policy(
    root: &Path,
    policy: CreationPolicy,
) -> (
    std::net::SocketAddr,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
) {
    fs::create_dir_all(root.join("public")).unwrap();
    fs::create_dir_all(root.join("spaces")).unwrap();
    let auth = Auth::new(SigningKey::from_seed(&[99; 32]), Default::default()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(serve_directory(
        listener,
        root.join("public"),
        auth,
        root.join("spaces"),
        policy,
        commonfabric_core_server::compile::CompileConfig {
            mode: commonfabric_core_server::compile::CompileMode::InProcess,
            ..Default::default()
        },
        async {
            let _ = done.await;
        },
    ));
    (addr, stop, task)
}
pub fn seed(
    dir: &Path,
    n: u8,
    plan: &ExecutablePlan,
    assets: PlanAssets,
    viewers: &[u8],
    seed: Bootstrap,
) {
    let owner = SigningKey::from_seed(&[viewers[0]; 32]);
    create(dir, n, &owner, plan);
    for &v in viewers {
        if v != viewers[0] {
            writer(dir, n, v);
        }
    }
    let mut db = Store::open(path(dir, n)).unwrap();
    let lineage = plan.header.lineage;
    assets.install(&mut db).unwrap();
    let root = commonfabric_core_store::instances::Instance {
        id: db.configured_instance(lineage).unwrap(),
        lineage,
        plan: commonfabric_core_ir::plan::executable_hash(plan).unwrap(),
        owner: None,
    };
    db.write(|w| {
        w.initialize_root(Some(PrincipalId(owner.did().digest())))?;
        w.install_root_candidate(root)?;
        w.set_root(Some(root.id))
    })
    .unwrap();
    let mut core = ExecSpaceCore::new(
        std::sync::Arc::new(assets),
        viewers.iter().map(|&v| PrincipalId(id(v))).collect(),
        seed,
    );
    core.open(&mut db).unwrap();
    db.park().unwrap();
}

pub fn synthetic(dir: &Path, n: u8, plan: &ExecutablePlan) {
    let owner = SigningKey::from_seed(&[1; 32]);
    create(dir, n, &owner, plan);
    let mut db = Store::open(path(dir, n)).unwrap();
    let lineage = plan.header.lineage;
    db.install_plan(plan).unwrap();
    let root = commonfabric_core_store::instances::Instance {
        id: db.configured_instance(lineage).unwrap(),
        lineage,
        plan: commonfabric_core_ir::plan::executable_hash(plan).unwrap(),
        owner: None,
    };
    db.write(|w| {
        w.initialize_root(Some(PrincipalId(owner.did().digest())))?;
        w.install_root_candidate(root)?;
        w.set_root(Some(root.id))
    })
    .unwrap();
    db.park().unwrap();
}

/// Standalone stores lock the database itself. Wait until the last writer
/// releases the lock before checking file descriptors or reopening it.
pub fn wait_for_park(path: std::path::PathBuf) {
    use commonfabric_core_store::binding::Error;
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match Store::open(&path) {
            Ok(store) => return store.park().unwrap(),
            Err(Error::SpaceLocked) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => panic!("Cannot reopen {path:?}: {e:?}"),
        }
    }
}
