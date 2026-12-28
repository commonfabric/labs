//! Signed deployment sockets, crash recovery and live SPACE contracts.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/dormant.rs"]
mod dormant;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    session::{ClientKind, Control, Open},
    source::{LockMode, SourceBundle, SourceMessage},
    space::reviewed_verb,
};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{Delegation, DelegationId, Kind, MlDsa65Did, Scope, Target};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::{CreationPolicy, Directory},
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_proof,
    },
    protocol::*,
};
use commonfabric_core_store::binding::Store;
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, get_with_bearer, hex, key};
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

include!("support/directory.rs");

#[tokio::test]
async fn device_enrollment_establishes_only_the_verified_issuers_home() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::configured(temp.path(), 99, SessionConfig::default()).await;
    let start = now() / 1000 * 1000;
    let month = 30 * 86_400_000u64;
    let scoped = |issuer, kind, scope, start, lifetime| {
        Delegation::issue(
            &key(issuer),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            kind,
            scope,
            start,
            Some(start + lifetime),
        )
        .unwrap()
        .encode()
        .unwrap()
    };
    let link = |issuer, kind, start, lifetime| scoped(issuer, kind, Scope::ALL, start, lifetime);
    // The scope that the browser shell gives a device.
    let device = Scope {
        further: false,
        ..Scope::ALL
    };
    let grant = scoped(1, Kind::Represents, device.clone(), start, month);
    let reader = Scope {
        role: commonfabric_core_identity::Role::Reader,
        ..device
    };
    let enroll = |chain, home| {
        open_enrolled(
            server.addr,
            2,
            ClientKind::Row,
            vec![chain],
            None,
            vec![],
            vec!["base".into()],
            Some(home),
        )
    };
    let mut invalid = grant.clone();
    *invalid.last_mut().unwrap() ^= 1;
    let mut unsigned = genesis(1, 1, start);
    // The last octet is inside the signature, so the `COSE_Sign1` still
    // reads and its signature does not verify.
    *unsigned.genesis.signature.last_mut().unwrap() ^= 1;
    for (chain, home) in [
        (invalid, genesis(1, 1, start)),
        (grant.clone(), unsigned),
        (grant.clone(), genesis(1, 3, start)),
        (
            link(3, Kind::Represents, start, month),
            genesis(3, 3, start),
        ),
        (link(1, Kind::ActsFor, start, 60_000), genesis(1, 1, start)),
        (
            scoped(1, Kind::Represents, reader, start, month),
            genesis(1, 1, start),
        ),
        (
            link(1, Kind::Represents, start, month + 1000),
            genesis(1, 1, start),
        ),
        (
            link(1, Kind::Represents, start - 120_000, 60_000),
            genesis(1, 1, start),
        ),
    ] {
        let (_, reply, _) = enroll(chain, home).await;
        assert!(matches!(reply, Control::Refused { .. }));
    }
    // None of the rejected attempts established the issuer's revocation index.
    assert!(matches!(
        server.open(2, vec![grant.clone()]).await.1,
        Control::Refused { .. }
    ));
    for (chain, time) in [
        (grant.clone(), start),
        (link(1, Kind::Represents, start, month), start + 1),
    ] {
        let (_, reply, _) = enroll(chain, genesis(1, 1, time)).await;
        assert!(matches!(reply, Control::Welcome { .. }));
    }
    assert!(matches!(
        server.open(2, vec![grant.clone()]).await.1,
        Control::Welcome { .. }
    ));
    // A fresh genesis cannot replace the original or erase a revocation.
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, start)).await);
    let proof = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Delegate(key(2).did().clone()),
    )
    .unwrap();
    let args = commonfabric_core_abi::space::arguments(
        &[(1, call::Value::Bytes(proof.encode().unwrap()))].into(),
    )
    .unwrap();
    let revoke = event(home, 7, SpaceVerbId::RevokeDelegation, args, None);
    assert!(matches!(
        invoke(&mut owner, revoke).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    assert!(matches!(
        enroll(grant, genesis(1, 1, start + 2)).await.1,
        Control::Refused { .. }
    ));
    server.stop().await;
}

/// T-IDENT-18.
#[tokio::test]
async fn a_revoked_device_cannot_enroll_on_a_new_server_with_a_saved_genesis() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Server::configured(first.path(), 99, SessionConfig::default()).await;
    let b = Server::configured(second.path(), 98, SessionConfig::default()).await;
    let start = now() / 1000 * 1000;
    let link = |server| {
        Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(server).did().clone()),
            Kind::Represents,
            Scope::ALL,
            start,
            Some(start + 86_400_000),
        )
        .unwrap()
        .encode()
        .unwrap()
    };
    let grant = link(99);
    let saved = genesis(1, 1, start);
    let enroll = |addr| {
        open_enrolled(
            addr,
            2,
            ClientKind::Row,
            vec![grant.clone()],
            None,
            vec![],
            vec!["base".into()],
            Some(saved.clone()),
        )
    };
    assert!(matches!(enroll(a.addr).await.1, Control::Welcome { .. }));
    let mut owner = a.connect(1).await;
    let home = (id(1), create(&mut owner, &saved).await);
    let proof = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Delegate(key(2).did().clone()),
    )
    .unwrap();
    let args = commonfabric_core_abi::space::arguments(
        &[(1, call::Value::Bytes(proof.encode().unwrap()))].into(),
    )
    .unwrap();
    assert!(matches!(
        invoke(
            &mut owner,
            event(home, 7, SpaceVerbId::RevokeDelegation, args, None)
        )
        .await
        .outcomes[0]
            .kind,
        Outcome::Committed { .. }
    ));
    assert!(matches!(enroll(a.addr).await.1, Control::Refused { .. }));
    // The person has never used the second server. The genesis makes no home
    // there for a delegation that names the first.
    assert!(matches!(enroll(b.addr).await.1, Control::Refused { .. }));
    assert!(matches!(
        b.open(2, vec![link(98)]).await.1,
        Control::Refused { .. }
    ));
    // It also opens no session once the person has a home there, where a
    // delegation that names the second server does.
    let mut owner = b.connect(1).await;
    create(&mut owner, &saved).await;
    assert!(matches!(enroll(b.addr).await.1, Control::Refused { .. }));
    assert!(matches!(
        b.open(2, vec![grant.clone()]).await.1,
        Control::Refused { .. }
    ));
    assert!(matches!(
        b.open(2, vec![link(98)]).await.1,
        Control::Welcome { .. }
    ));
    a.stop().await;
    b.stop().await;
}

/// T-IDENT-6.
#[tokio::test]
async fn a_revocation_ends_an_agents_month_of_access_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let start = now() / 1000 * 1000;
    let month = 30 * 86_400_000u64;
    let link = |lifetime| {
        Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            start,
            Some(start + lifetime),
        )
        .unwrap()
    };
    let bytes = |value: Vec<u8>| {
        commonfabric_core_abi::space::arguments(&[(1, call::Value::Bytes(value))].into()).unwrap()
    };
    let server = Server::configured(temp.path(), 99, SessionConfig::default()).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, start)).await);

    let excessive = link(month + 1000).encode().unwrap();
    assert!(matches!(
        server.open(2, vec![excessive.clone()]).await.1,
        Control::Refused { .. }
    ));
    let record = event(
        home,
        7,
        SpaceVerbId::RecordDelegation,
        bytes(excessive),
        None,
    );
    assert!(!matches!(
        invoke(&mut owner, record).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));

    let accepted = link(month);
    let chain = vec![accepted.encode().unwrap()];
    let record = event(
        home,
        8,
        SpaceVerbId::RecordDelegation,
        bytes(chain[0].clone()),
        None,
    );
    assert!(matches!(
        invoke(&mut owner, record).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let (mut agent, reply) = server.open(2, chain.clone()).await;
    assert!(matches!(reply, Control::Welcome { .. }), "{reply:?}");
    subscribe(&mut agent, home, 1).await;

    let proof = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Id(accepted.id),
    )
    .unwrap();
    let revoke = event(
        home,
        9,
        SpaceVerbId::RevokeDelegation,
        bytes(proof.encode().unwrap()),
        None,
    );
    assert!(matches!(
        invoke(&mut owner, revoke).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    // The agent sends nothing. The server closes its session by itself.
    assert!(matches!(
        Control::decode(&receive(&mut agent).await),
        Some(Control::Closing {
            reason: commonfabric_core_abi::session::Closing::Authority,
            ..
        })
    ));
    assert!(matches!(
        server.open(2, chain.clone()).await.1,
        Control::Refused { .. }
    ));
    server.stop().await;
    let server = Server::configured(temp.path(), 99, SessionConfig::default()).await;
    assert!(matches!(
        server.open(2, chain).await.1,
        Control::Refused { .. }
    ));
    server.stop().await;
}

#[tokio::test]
async fn a_delegation_that_home_holds_is_rejected_and_leaves_no_record() {
    let temp = tempfile::tempdir().unwrap();
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 60_000),
    )
    .unwrap();
    let arguments = commonfabric_core_abi::space::arguments(
        &[(1, call::Value::Bytes(link.encode().unwrap()))].into(),
    )
    .unwrap();
    let server = Server::start(temp.path(), 99).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, start)).await);
    let record = |n| {
        event(
            home,
            n,
            SpaceVerbId::RecordDelegation,
            arguments.clone(),
            None,
        )
    };
    assert!(matches!(
        invoke(&mut owner, record(7)).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));

    let file = sharded_path(&temp.path().join("directory/data"), home.0).join("space.sqlite");
    let store =
        rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    // Every connection sees another's commit as a new version.
    let version = || -> i64 {
        store
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .unwrap()
    };
    let before = version();
    for _ in 0..2 {
        assert!(matches!(
            &invoke(&mut owner, record(8)).await.replies[0].kind,
            Outcome::Rejected { reason } if reason.class() == ReasonClass::Guard
        ));
    }
    assert_eq!(version(), before);
    // The same event still returns its own outcome.
    assert!(matches!(
        invoke(&mut owner, record(7)).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    drop(store);
    server.stop().await;
}

#[tokio::test]
async fn t_space_1_signed_creation_is_serialized_and_survives_restart() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let server = Server::start(dir, 99).await;
    let (mut a, mut b) = (server.connect(1).await, server.connect(1).await);
    let g = genesis(10, 1, 7);
    let (first, second) = tokio::join!(
        exchange(&mut a, g.encode().unwrap()),
        exchange(&mut b, g.encode().unwrap())
    );
    assert_eq!(first, second);
    let CreateResult::Created { space_instance, .. } = Created::decode(&first).unwrap().result
    else {
        panic!()
    };
    assert_eq!(create(&mut a, &g).await, space_instance);
    let me = subscribe(&mut a, (id(10), space_instance), 1).await;
    assert!(me.rows.windows(5).any(|w| w == [7, 3, 0, 0, 0]));
    let mut wrong = genesis(11, 1, 8);
    // The last byte of the signature, which ends the `COSE_Sign1`.
    *wrong.genesis.signature.last_mut().unwrap() ^= 1;
    let mut other = server.connect(2).await;
    let no_role = exchange(&mut other, g.encode().unwrap()).await;
    let mut retry = server.connect(1).await;
    assert_eq!(
        no_role,
        exchange(&mut retry, genesis(10, 1, 8).encode().unwrap()).await
    );
    assert_eq!(
        Created::decode(&no_role).unwrap().result,
        CreateResult::Refused
    );
    for invalid in [wrong, genesis(11, 2, 8)] {
        let reply = exchange(&mut a, invalid.encode().unwrap()).await;
        assert_eq!(
            Created::decode(&reply).unwrap().result,
            CreateResult::Refused
        );
    }
    let denied = exchange(&mut other, genesis(11, 2, 8).encode().unwrap()).await;
    assert_eq!(
        Created::decode(&denied).unwrap().result,
        CreateResult::Refused
    );
    server.stop().await;
    for name in ["records", "data"] {
        assert_eq!(
            fs::read_dir(dir.join("directory").join(name))
                .unwrap()
                .count(),
            1
        );
    }
    let server = Server::start(dir, 99).await;
    let mut s = server.connect(1).await;
    assert_eq!(first, exchange(&mut s, g.encode().unwrap()).await);
    create(&mut s, &genesis(11, 1, 1)).await;
    assert_eq!(create(&mut s, &g).await, space_instance);
    let over = exchange(&mut s, genesis(12, 1, 2).encode().unwrap()).await;
    assert_eq!(
        Created::decode(&over).unwrap().result,
        CreateResult::Refused
    );
    server.stop().await;
}

#[test]
fn t_space_1_crash_before_publication_removes_the_whole_unpublished_store() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = Directory::open(root, policy()).unwrap();
    assert!(Directory::open(root, policy()).is_err());
    drop(dir);
    let orphan = sharded_path(&root.join("data"), id(10));
    fs::create_dir_all(&orphan).unwrap();
    // The quota reservation and recovery mark precede file creation.
    let catalog = rusqlite::Connection::open(root.join("catalog.sqlite")).unwrap();
    catalog
        .execute("INSERT INTO creators VALUES(?,1)", [id(1)])
        .unwrap();
    catalog
        .execute("INSERT INTO active VALUES(?,?,1)", [id(10), id(1)])
        .unwrap();
    drop(catalog);
    let journal = sharded_path(&root.join("restore"), id(10));
    fs::create_dir_all(journal.parent().unwrap()).unwrap();
    fs::write(&journal, b"partial").unwrap();
    let store = Store::open(orphan.join("space.sqlite")).unwrap();
    let founder = PrincipalId(id(1));
    drop(
        core::SpaceInstance::create(
            store,
            core::Genesis {
                first_owner: founder,
                space_id: id(10),
                created_at_ms: 8,
                root_lineage: None,
            },
            false,
        )
        .unwrap(),
    );
    assert!(orphan.join("space.sqlite").exists());
    assert!(!orphan.join("space.sqlite.space").exists());
    let dir = Directory::open(root, policy()).unwrap();
    assert!(!orphan.exists());
    assert!(!journal.exists());
    assert!(matches!(
        dir.create(founder, &genesis(10, 1, 1).genesis).unwrap(),
        CreateResult::Created { .. }
    ));
}

/// Two spaces with a reader each, on a server that has stopped.
async fn two_stopped_spaces(dir: &Path) -> [Space; 2] {
    let server = Server::start(dir, 99).await;
    let (mut owner, first) = setup(&server).await;
    let second = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    for (n, space) in [(1, first), (2, second)] {
        let verb = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, n, verb).await;
    }
    server.stop().await;
    [first, second]
}

fn remove_catalog(root: &Path) {
    for name in ["catalog.sqlite", "catalog.sqlite-wal", "catalog.sqlite-shm"] {
        let file = root.join(name);
        if file.exists() {
            fs::remove_file(file).unwrap();
        }
    }
}

fn move_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(from, to).unwrap();
}

#[tokio::test]
async fn t_space_1_a_start_keeps_spaces_whose_registrations_are_missing() {
    // The registrations that are missing, and whether anything but the
    // databases came back from the backup.
    for (missing, empty, journals) in [(2, false, true), (2, true, true), (2, true, false)]
        .into_iter()
        .chain([(1, true, true)])
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directory");
        let spaces = two_stopped_spaces(dir.path()).await;
        let saved = dir.path().join("saved");
        remove_catalog(&root);
        move_tree(&root.join("records"), &saved.join("records"));
        if empty {
            fs::create_dir(root.join("records")).unwrap();
        }
        if missing == 1 {
            let kept = |root: &Path| sharded_path(&root.join("records"), spaces[0].0);
            fs::create_dir_all(kept(&root).parent().unwrap()).unwrap();
            fs::copy(kept(&saved), kept(&root)).unwrap();
        }
        if !journals {
            move_tree(&root.join("restore"), &saved.join("restore"));
        }
        let databases = spaces.map(|(space, _)| {
            let data = sharded_path(&root.join("data"), space);
            data.join("space.sqlite")
        });
        let content = databases.each_ref().map(|file| fs::read(file).unwrap());
        // Another start finds the same files and gives the same answer.
        for _ in 0..2 {
            let Err(refusal) = Directory::open(&root, policy()) else {
                panic!("The directory opened with {missing} registrations missing");
            };
            let refusal = refusal.to_string();
            let count = format!("for {missing} of the spaces in ");
            assert!(refusal.contains(&count), "{refusal}");
            for (n, (space, _)) in spaces.iter().enumerate() {
                let named = refusal.contains(&registration_shard(*space));
                assert_eq!(named, n + missing >= 2, "{refusal}");
                assert!(!refusal.contains(&hex(space)), "{refusal}");
            }
            let found = databases.each_ref().map(|file| fs::read(file).unwrap());
            assert!(found == content, "A start changed a database");
        }

        for name in ["records", "restore"] {
            if saved.join(name).exists() {
                let _ = fs::remove_dir_all(root.join(name));
                fs::rename(saved.join(name), root.join(name)).unwrap();
            }
        }
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        for (n, space) in [10, 11].into_iter().zip(spaces) {
            let found = create(&mut owner, &genesis(n, 1, u64::from(n) - 3)).await;
            assert_eq!(found, space.1);
            // Only a member can read the space.
            let mut reader = server.connect(2).await;
            subscribe(&mut reader, space, 2).await;
        }
        server.stop().await;
    }
}

#[tokio::test]
async fn t_space_1_a_start_without_a_catalog_removes_only_unfinished_creations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("directory");
    let spaces = two_stopped_spaces(dir.path()).await;
    remove_catalog(&root);
    // A creation can stop before it makes the database, in it, or after it
    // wrote the genesis.
    let unfinished = [12, 13, 14].map(|n| sharded_path(&root.join("data"), id(n)));
    for data in &unfinished {
        fs::create_dir_all(data).unwrap();
    }
    fs::write(unfinished[1].join("space.sqlite"), b"").unwrap();
    let store = Store::open(unfinished[2].join("space.sqlite")).unwrap();
    let founder = PrincipalId(id(1));
    let start = core::Genesis {
        first_owner: founder,
        space_id: id(14),
        created_at_ms: 8,
        root_lineage: None,
    };
    drop(core::SpaceInstance::create(store, start, false).unwrap());
    // Its genesis key shows that a creation has finished, and a file that
    // creation does not make shows that somebody used or saved the space.
    let key_file = sharded_path(&root.join("restore"), id(14)).with_extension("pub");
    fs::create_dir_all(key_file.parent().unwrap()).unwrap();
    for sign in [
        key_file,
        unfinished[0].join("files.sqlite"),
        unfinished[1].join("space.sqlite.bak"),
    ] {
        fs::write(&sign, b"sign").unwrap();
        let Err(refusal) = Directory::open(&root, policy()) else {
            panic!("The directory opened with {}", sign.display());
        };
        let refusal = refusal.to_string();
        assert!(refusal.contains("for 1 of the spaces"), "{refusal}");
        assert!(unfinished.iter().all(|data| data.is_dir()));
        fs::remove_file(sign).unwrap();
    }

    drop(Directory::open(&root, policy()).unwrap());
    assert!(unfinished.iter().all(|data| !data.exists()));
    for (space, _) in spaces {
        assert!(sharded_path(&root.join("data"), space).is_dir());
    }
}

#[tokio::test]
async fn t_space_1_a_start_without_records_removes_unfinished_creations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("directory");
    let unfinished = [12, 13].map(|n| sharded_path(&root.join("data"), id(n)));
    for data in &unfinished {
        fs::create_dir_all(data).unwrap();
    }
    fs::write(unfinished[1].join("space.sqlite"), b"").unwrap();
    drop(Directory::open(&root, policy()).unwrap());
    assert!(unfinished.iter().all(|data| !data.exists()));
    assert!(root.join("records").is_dir());
}

#[tokio::test]
async fn t_space_1_a_start_with_an_unreadable_catalog_removes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("directory");
    let [(kept, _), (deleted, _)] = two_stopped_spaces(dir.path()).await;
    let data = [kept, deleted].map(|space| sharded_path(&root.join("data"), space));
    fs::write(
        sharded_path(&root.join("records"), deleted),
        br#""Deleted""#,
    )
    .unwrap();
    // A stop interrupted the removal of a third space.
    let moved = root.join("data").join(format!(".tmp-{}", hex(&id(12))));
    fs::create_dir(&moved).unwrap();
    remove_catalog(&root);
    fs::write(root.join("catalog.sqlite"), [b'x'; 4096]).unwrap();
    for _ in 0..2 {
        let Err(refusal) = Directory::open(&root, policy()) else {
            panic!("The directory opened with an unreadable catalog");
        };
        assert!(refusal.to_string().contains("catalog.sqlite"), "{refusal}");
        assert!(data.iter().all(|d| d.join("space.sqlite").is_file()));
        assert!(moved.exists());
    }

    // The registrations give the catalog again, and with it the deletion that
    // one of them records.
    remove_catalog(&root);
    for _ in 0..2 {
        drop(Directory::open(&root, policy()).unwrap());
        assert!(data[0].join("space.sqlite").is_file());
        assert!(!data[1].exists());
        assert!(!moved.exists());
    }
}

/// The part of a registration's path that a message shows.
fn registration_shard(space: [u8; 32]) -> String {
    let name = hex(&space);
    format!("records/{}/{}/", &name[..2], &name[2..4])
}

#[tokio::test]
async fn t_space_1_a_start_with_a_catalog_keeps_spaces_without_a_registration() {
    // The first catalog has both spaces parked. The second one is a copy from
    // the time of the creations, and its spaces need recovery at the start.
    for creating in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directory");
        let spaces = two_stopped_spaces(dir.path()).await;
        let registrations = spaces.map(|space| sharded_path(&root.join("records"), space.0));
        let saved = registrations.clone().map(|file| fs::read(file).unwrap());
        let catalog = rusqlite::Connection::open(root.join("catalog.sqlite")).unwrap();
        catalog.execute("DELETE FROM active", []).unwrap();
        for (space, _) in spaces.iter().filter(|_| creating) {
            catalog
                .execute("INSERT INTO active VALUES(?,?,1)", [*space, id(1)])
                .unwrap();
        }
        drop(catalog);
        for file in &registrations {
            fs::remove_file(file).unwrap();
        }
        let create = |directory: &Directory, n: usize| {
            let again = genesis(10 + n as u8, 1, [7, 8][n]).genesis;
            directory.create(PrincipalId(id(1)), &again)
        };
        for _ in 0..2 {
            let directory = Directory::open(&root, policy()).unwrap();
            for (n, space) in spaces.iter().enumerate() {
                let data = sharded_path(&root.join("data"), space.0);
                assert!(data.join("space.sqlite").is_file());
                assert!(sharded_path(&root.join("restore"), space.0).is_file());
                let refusal = create(&directory, n).unwrap_err().to_string();
                let shard = registration_shard(space.0);
                assert_eq!(refusal.contains(&shard), !creating, "{refusal}");
            }
        }

        // A running server serves the spaces once they are registered again.
        let directory = Directory::open(&root, policy()).unwrap();
        for (file, bytes) in registrations.iter().zip(saved) {
            fs::write(file, bytes).unwrap();
        }
        for (n, space) in spaces.iter().enumerate() {
            let found = async {
                loop {
                    if let Ok(CreateResult::Created { space_instance, .. }) = create(&directory, n)
                    {
                        break space_instance;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            assert_eq!(timeout(LIMIT, found).await.unwrap(), space.1);
        }
        drop(directory);
        let server = Server::start(dir.path(), 99).await;
        for space in spaces {
            subscribe(&mut server.connect(2).await, space, 2).await;
        }
        server.stop().await;
    }
}

// A server of the earlier format can have written the space, and one of an
// unknown format cannot be read.
#[tokio::test]
async fn t_space_1_a_start_keeps_an_unregistered_space_of_another_format() {
    for format in ["5", "999"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directory");
        let [(space, _), _] = two_stopped_spaces(dir.path()).await;
        remove_catalog(&root);
        fs::remove_file(sharded_path(&root.join("records"), space)).unwrap();
        fs::remove_dir_all(root.join("restore")).unwrap();
        let database = sharded_path(&root.join("data"), space).join("space.sqlite");
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute(
            "UPDATE meta SET v=CAST(? AS BLOB) WHERE k='format'",
            [format],
        )
        .unwrap();
        drop(db);
        for _ in 0..2 {
            let Err(refusal) = Directory::open(&root, policy()) else {
                panic!("The directory opened with format {format}");
            };
            let refusal = refusal.to_string();
            assert!(refusal.contains(&registration_shard(space)), "{refusal}");
            assert!(database.is_file());
        }
    }
}

fn resolve(addr: SocketAddr, space: [u8; 32]) -> Vec<u8> {
    Resolve {
        request_id: 9,
        address: format!("cf://{addr}/{}/~space", did(&space)),
    }
    .encode()
    .unwrap()
}

fn probes(addr: SocketAddr, (space, instance): Space) -> Vec<Vec<u8>> {
    vec![
        subscription(space, instance, 2),
        resolve(addr, space),
        Describe {
            request_id: 9,
            space,
            instance,
        }
        .encode()
        .unwrap(),
        ClientMessage::Event(event(
            (space, instance),
            1,
            SpaceVerbId::Leave,
            SpaceVerb::Leave.arguments(),
            None,
        ))
        .encode()
        .unwrap(),
        OutcomeQuery {
            request_id: 9,
            space_id: space,
            target: [3; 32],
            client_event_id: [1; 32],
        }
        .encode()
        .unwrap(),
        review(space, SpaceVerbId::Grant),
        ClientMessage::DesignateRoot {
            space: space.to_vec(),
            instance: Some(instance.to_vec()),
            client_event_id: vec![2; 32],
        }
        .encode()
        .unwrap(),
        SourceMessage::FetchSource {
            request_id: 9,
            space: space.to_vec(),
            plan_hash: [9; 32],
        }
        .encode()
        .unwrap(),
        SourceMessage::SavePattern {
            request_id: 9,
            space: space.to_vec(),
            bundle: SourceBundle {
                entry: "a.ts".into(),
                modules: [("a.ts".into(), "".into())].into(),
                lock: None,
            },
            lock_mode: LockMode::Init,
            expected_plan_hash: None,
        }
        .encode()
        .unwrap(),
    ]
}

async fn missing(s: &mut Socket, addr: SocketAddr, target: Space) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for request in probes(addr, target) {
        let mut reply = exchange(s, request.clone()).await;
        match request[5] {
            20 => assert_eq!(
                ResolvedMessage::decode(&reply).unwrap().result,
                Resolved::NotFound
            ),
            8 | 9 => assert!(matches!(
                SourceMessage::decode(&reply),
                Some(
                    SourceMessage::SourceReply {
                        result: commonfabric_core_abi::source::SourceResult::Refused,
                        ..
                    } | SourceMessage::SavePatternResult {
                        result: commonfabric_core_abi::source::SaveResult::Refused,
                        ..
                    }
                )
            )),
            3 | 12 => assert!(
                matches!(&FrameMessage::decode_batch(&reply).unwrap().0.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound)
            ),
            _ => assert!(matches!(
                ServerMessage::decode(&reply).unwrap(),
                ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::NotFound,
                    ..
                })
            )),
        }
        // Only the shared socket ordinal changes across requests.
        reply[10..18].fill(0);
        out.push(reply);
    }
    out
}

#[tokio::test]
async fn t_space_2_other_requests_create_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    missing(&mut s, server.addr, (id(10), [5; 32])).await;
    for name in ["records", "data"] {
        assert_eq!(
            fs::read_dir(dir.path().join("directory").join(name))
                .unwrap()
                .count(),
            0
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn t_space_6_revocation_ends_only_affected_demand_and_regrant_reuses_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut reader = server.connect(2).await;
    let mut third = server.connect(3).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    subscribe(&mut owner, target, 3).await;
    subscribe(&mut third, target, 2).await;
    for (i, subject) in [person(2), Subject::Everyone].into_iter().enumerate() {
        let n = 2 + i as u8 * 3;
        commit(
            &mut owner,
            target,
            n,
            SpaceVerb::Grant(subject, Role::Reader),
        )
        .await;
        let _ = FrameMessage::decode_batch(&receive(&mut third).await).unwrap();
        subscribe(&mut reader, target, 2).await;
        let queued = event(
            target,
            n,
            SpaceVerbId::Leave,
            SpaceVerb::Leave.arguments(),
            None,
        );
        let kept = commit(&mut owner, target, n + 1, SpaceVerb::Revoke(subject)).await;
        assert_eq!(kept.deltas.len(), 1);
        let (batch, ended) = FrameMessage::decode_batch(&receive(&mut reader).await).unwrap();
        assert!(batch.deltas.is_empty());
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].sub_id, 2);
        let (active, denied) = FrameMessage::decode_batch(&receive(&mut third).await).unwrap();
        assert!(denied.is_empty());
        assert_eq!(active.deltas[0].positions, kept.deltas[0].positions);
        let denied = invoke(&mut reader, queued).await;
        assert!(
            matches!(&denied.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound)
        );
    }
    commit(
        &mut owner,
        target,
        9,
        SpaceVerb::Grant(person(2), Role::Owner),
    )
    .await;
    subscribe(&mut reader, target, 1).await;
    subscribe(&mut reader, target, 3).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let (batch, ended) = FrameMessage::decode_batch(&receive(&mut reader).await).unwrap();
    assert!(ended.is_empty());
    assert_eq!(batch.deltas.len(), 2);
    assert!(batch.deltas.iter().any(|d| d.sub_id == 3));
    assert!(batch.deltas.iter().any(|d| d.sub_id == 1));
    commit(
        &mut owner,
        target,
        11,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    // A sender keeps the personal me view across the role change.
    let (batch, ended) = FrameMessage::decode_batch(&receive(&mut reader).await).unwrap();
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].sub_id, 3);
    assert_eq!(batch.deltas.len(), 1);
    assert_eq!(batch.deltas[0].sub_id, 1);
    server.stop().await;
}

#[tokio::test]
async fn t_space_9_tombstone_survives_restart_and_directory_move() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut member = server.connect(2).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Owner),
    )
    .await;
    let delete = SpaceVerb::Delete(target.0);
    let m = signed(&mut owner, target, 2, delete, 1).await;
    assert!(
        matches!(&invoke(&mut owner, m).await.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::Guard)
    );
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    subscribe(&mut member, target, 2).await;
    subscribe(&mut owner, target, 3).await;
    let m = signed(&mut owner, target, 4, delete, 1).await;
    let (last, ended) = FrameMessage::decode_batch(
        &exchange(&mut owner, ClientMessage::Event(m).encode().unwrap()).await,
    )
    .unwrap();
    assert!(matches!(last.outcomes[0].kind, Outcome::Committed { .. }));
    assert_eq!(ended[0].sub_id, 3);
    assert_eq!(
        FrameMessage::decode_batch(&receive(&mut member).await)
            .unwrap()
            .1[0]
            .sub_id,
        2
    );
    let absent = missing(&mut owner, server.addr, (id(11), target.1)).await;
    assert_eq!(absent, missing(&mut owner, server.addr, target).await);
    assert_eq!(absent, missing(&mut member, server.addr, target).await);
    server.stop().await;
    assert!(!sharded_path(&dir.path().join("directory/data"), target.0).exists());
    let moved = tempfile::tempdir().unwrap();
    for (path, server_id) in [(dir.path(), 99), (moved.path(), 98)] {
        if server_id == 98 {
            fs::rename(dir.path().join("directory"), path.join("directory")).unwrap();
        }
        let server = Server::start(path, server_id).await;
        for n in 1..=3 {
            let mut s = server.connect(n).await;
            assert_eq!(absent, missing(&mut s, server.addr, target).await);
            let bytes = exchange(&mut s, genesis(10, 1, 7).encode().unwrap()).await;
            assert_eq!(
                Created::decode(&bytes).unwrap().result,
                CreateResult::Refused
            );
        }
        server.stop().await;
    }
}

#[tokio::test]
async fn t_space_10_only_the_requested_space_is_disclosed() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    create(&mut owner, &genesis(11, 1, 8)).await;
    let (mut session, control) = server.open(1, vec![]).await;
    let Control::Welcome {
        token,
        renewal_nonce,
        ..
    } = control
    else {
        panic!()
    };
    let other = id(11);
    let check = |bytes: &[u8]| {
        assert!(!bytes.windows(32).any(|v| v == other));
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains(&did(&other)) && !text.contains(&hex(&other)));
    };
    check(&control.encode().unwrap());
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&commonfabric_core_server::lifecycle::renew_bytes(
                &renewal_nonce,
            ))
            .unwrap()
            .to_vec(),
    };
    let renewed = exchange(&mut session, renewal.encode().unwrap()).await;
    assert!(matches!(
        Control::decode(&renewed),
        Some(Control::Renewed { .. })
    ));
    check(&renewed);
    for route in ["/auth/dev/1", "/dev/sign"] {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut http = tokio::net::TcpStream::connect(server.addr).await.unwrap();
        let body = serde_json::json!({"server":did(&id(99)), "nonce":hex(&[1;32])}).to_string();
        let request = format!(
            "POST {route} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            server.addr,
            hex(&token),
            body.len()
        );
        http.write_all(request.as_bytes()).await.unwrap();
        let mut response = vec![];
        timeout(LIMIT, http.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with(b"HTTP/1.1 404"));
        check(&response);
    }
    for path in [
        "/",
        "/health",
        "/spaces",
        "/api/spaces",
        "/api/bootstrap",
        "/.well-known/cf-server",
        "/plans/list",
        "/build-manifest.json",
        "/api/compile",
        "/ws",
        "/assets/list",
        "/api/source/list",
        "/spaces/list/ws",
    ] {
        let (status, body) = get_with_bearer(server.addr, path, Some(&hex(&token))).await;
        if path == "/spaces" || path == "/api/spaces" {
            assert_eq!(status, 404);
        }
        check(&body);
    }
    let resolved = exchange(&mut owner, resolve(server.addr, target.0)).await;
    assert!(
        matches!(ResolvedMessage::decode(&resolved).unwrap().result, Resolved::Found { entity, .. } if entity == target.1)
    );
    check(&resolved);
    let desc = exchange(
        &mut owner,
        Describe {
            request_id: 1,
            space: target.0,
            instance: target.1,
        }
        .encode()
        .unwrap(),
    )
    .await;
    let described = Described::decode(&desc).unwrap();
    // The two delegation verbs and the listing exist only at home.
    let mut expected: Vec<_> = core::SPACE_VIEWS
        .iter()
        .copied()
        .chain(core::following::VIEWS.iter().map(|v| v.1))
        .chain(core::following::VERBS.iter().map(|v| v.0))
        .chain([core::requests::VIEW.1, core::RUNTIME_UPDATE_STATEMENTS.1])
        .chain(core::requests::VERBS.iter().map(|v| v.0))
        .chain(core::SPACE_VERBS.iter().map(|(name, _)| *name))
        .filter(|name| {
            !matches!(
                *name,
                "delegations" | "record-delegation" | "revoke-delegation"
            )
        })
        .collect();
    expected.sort_unstable();
    let mut names: Vec<_> = described.exports.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, expected);
    check(&desc);
    for view in 1..=4 {
        check(&exchange(&mut owner, subscription(target.0, target.1, view)).await);
    }
    check(&exchange(&mut owner, genesis(10, 1, 7).encode().unwrap()).await);
    let window = ClientMessage::Window(WindowMessage {
        sub_id: 1,
        request_id: 42,
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
    });
    check(&exchange(&mut owner, window.encode().unwrap()).await);
    let end = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 });
    owner
        .send(Message::Binary(end.encode().unwrap().into()))
        .await
        .unwrap();
    for request in probes(server.addr, target).into_iter().skip(3) {
        check(&exchange(&mut owner, request).await);
    }
    server.stop().await;
}

fn grant() -> SpaceVerb<'static> {
    SpaceVerb::Grant(person(3), Role::Reader)
}

#[tokio::test]
async fn t_space_12_only_the_authenticated_signing_device_can_confirm_a_review() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut grants = vec![];
    for kind in [Kind::ActsFor, Kind::Represents] {
        let start = now() / 1000 * 1000;
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            start,
            Some(start + 60000),
        )
        .unwrap();
        let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
        if kind == Kind::ActsFor {
            assert!(matches!(control, Control::Welcome { .. }));
            // Every surface requests the same challenge before the gesture.
            for handler in [1, 2, 4, 5, 6] {
                let verb = reviewed_verb(handler).unwrap();
                let denied = exchange(&mut device, review(target.0, verb)).await;
                assert!(matches!(
                    ServerMessage::decode(&denied),
                    Ok(ServerMessage::Refusal(_))
                ));
            }
            continue;
        }
        assert!(matches!(control, Control::Welcome { .. }));
        let mut m = signed(&mut device, target, 1, grant(), 1).await;
        let challenge = commonfabric_core_abi::space::decode_evidence(m.evidence.as_ref().unwrap())
            .unwrap()
            .review
            .nonce;
        assert!(
            matches!(&invoke(&mut device, m.clone()).await.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence)
        );
        m.client_event_id = vec![2; 32];
        m.evidence = Some(evidence(2, target.0, grant().id(), &m.arguments, challenge));
        let committed = invoke(&mut device, m.clone()).await;
        assert!(matches!(
            committed.outcomes[0].kind,
            Outcome::Committed { .. }
        ));
        assert_eq!(
            invoke(&mut device, m.clone()).await.replies,
            committed.replies
        );
        grants.push(m.clone());
        m.client_event_id = vec![3; 32];
        assert!(matches!(
            invoke(&mut device, m).await.outcomes[0].kind,
            Outcome::Refused { .. }
        ));
    }
    let changes = subscribe(&mut owner, target, 4).await;
    assert_eq!(changes.positions.space, 2);
    assert!(changes.rows.windows(5).any(|w| w == [7, 2, 0, 0, 0]));
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    assert_eq!(
        subscribe(&mut s, target, 4).await.positions,
        changes.positions
    );
    let m = grants.pop().unwrap();
    let query = OutcomeQuery {
        request_id: 7,
        space_id: target.0,
        target: m.outcome_target().unwrap(),
        client_event_id: [2; 32],
    }
    .encode()
    .unwrap();
    let state = Settled::decode(&exchange(&mut s, query.clone()).await)
        .unwrap()
        .state;
    assert!(matches!(
        state,
        SettledState::Found(call::Outcome {
            disposition: Disposition::Committed { .. },
            ..
        })
    ));
    let mut reader = server.connect(3).await;
    assert!(matches!(
        Settled::decode(&exchange(&mut reader, query).await)
            .unwrap()
            .state,
        SettledState::NotRecorded { .. }
    ));
    assert!(invoke(&mut s, m).await.deltas.is_empty());
    server.stop().await;
}

#[tokio::test]
async fn t_space_12_every_reviewed_verb_rejects_mismatched_evidence_across_restart() {
    for surface in [ReviewSurface::Terminal, ReviewSurface::Native] {
        reject_mismatched_evidence(surface).await;
    }
}

async fn reject_mismatched_evidence(surface: ReviewSurface) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Owner),
    )
    .await;
    let mut other = server.connect(2).await;
    let mut cases = vec![];
    let mut n = 10;
    for handler in [1, 2, 4, 5, 6] {
        let verb = reviewed_verb(handler).unwrap();
        let args = match verb {
            SpaceVerbId::Grant => grant().arguments(),
            SpaceVerbId::Revoke => SpaceVerb::Revoke(person(2)).arguments(),
            SpaceVerbId::Delete => SpaceVerb::Delete(target.0).arguments(),
            SpaceVerbId::Recover => commonfabric_core_abi::space::arguments(
                &[(1, call::Value::Bytes(0u64.to_le_bytes().to_vec()))].into(),
            )
            .unwrap(),
            SpaceVerbId::Invite => commonfabric_core_abi::space::invitation_arguments(
                SpaceVerb::Invite(core::Invite {
                    id: [8; 16],
                    role: Role::Reader,
                    addressee: Some(PrincipalId(id(3))),
                    max_uses: 1,
                    expires_at_ms: now() as i64 + 30000,
                    note: "join",
                    space_name: None,
                    inviter_name: None,
                    secret: None,
                }),
            )
            .unwrap(),
            _ => unreachable!(),
        };
        let signed_args = review_arguments(verb, &args);
        let own = nonce(&mut owner, target.0, verb).await;
        let foreign = nonce(&mut other, target.0, verb).await;
        let wrong = if verb == SpaceVerbId::Grant {
            SpaceVerbId::Delete
        } else {
            SpaceVerbId::Grant
        };
        for proof in [
            None,
            Some(evidence_on(surface, 1, target.0, verb, b"other", own)),
            Some(evidence_on(surface, 1, target.0, wrong, &signed_args, own)),
            Some(evidence_on(surface, 1, id(11), verb, &signed_args, own)),
            Some(evidence_on(
                surface,
                1,
                target.0,
                verb,
                &signed_args,
                foreign,
            )),
            Some(evidence_on(surface, 2, target.0, verb, &signed_args, own)),
        ] {
            let m = event(target, n, verb, args.clone(), proof);
            assert!(matches!(
                &invoke(&mut owner, m.clone()).await.outcomes[0].kind,
                Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence
            ));
            cases.push(m);
            n += 1;
        }
    }
    server.stop().await;
    {
        let store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let mut space = core::SpaceInstance::open(store, true).unwrap();
        for handler in [1, 2, 4, 5, 6] {
            let verb = reviewed_verb(handler).unwrap();
            let expired = space
                .reviews()
                .issue_nonce(target.0, verb, PrincipalId(id(1)), false, 1, 1)
                .unwrap();
            let args = cases
                .iter()
                .find(|e| e.handler == handler)
                .unwrap()
                .arguments
                .clone();
            let proof = evidence_on(
                surface,
                1,
                target.0,
                verb,
                &review_arguments(verb, &args),
                expired.nonce,
            );
            cases.push(event(target, n, verb, args, Some(proof)));
            n += 1;
        }
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    for mut m in cases {
        // A new event ID forces verification through the recovered nonce table.
        m.client_event_id[0] += 100;
        assert!(matches!(
            &invoke(&mut owner, m).await.outcomes[0].kind,
            Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence
        ));
    }
    assert_eq!(subscribe(&mut owner, target, 4).await.positions.space, 2);
    server.stop().await;
}

// Invitations bind the secret digest and member-access warning.
fn review_arguments(verb: SpaceVerbId, args: &[u8]) -> Vec<u8> {
    if verb == SpaceVerbId::Invite {
        commonfabric_core_abi::space::space_verb(verb as u32, args)
            .unwrap()
            .arguments()
    } else {
        args.to_vec()
    }
}

#[tokio::test]
async fn t_space_1_a_root_requires_a_matching_installed_plan() {
    use commonfabric_core_ir::plan::LineageId;
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    installed::root(dir.path(), 10, &key(1), &plan);
    let settings = serde_json::json!({"creators": {(did(&id(1))): 1}});
    fs::write(dir.path().join("creation.json"), settings.to_string()).unwrap();
    let lineage = plan.header.lineage;
    let mut g = genesis(10, 1, 7);
    let mut root_id = None;
    for attempt in 0..2 {
        let server = Server::start(dir.path(), 99).await;
        let mut s = server.connect(1).await;
        g.genesis.root = Some(LineageId([77; 32]));
        g.genesis.sign(&key(10)).unwrap();
        let refused = exchange(&mut s, g.encode().unwrap()).await;
        assert_eq!(
            Created::decode(&refused).unwrap().result,
            CreateResult::Refused
        );
        g.genesis.root = Some(lineage);
        g.genesis.sign(&key(10)).unwrap();
        let instance = create(&mut s, &g).await;
        let first = subscribe(&mut s, (id(10), instance), 2).await;
        assert!(first.rows.windows(32).any(|w| w == lineage.0));
        let addr = Resolve {
            request_id: 1,
            address: format!("cf://{}/{}/~root", server.addr, did(&id(10))),
        };
        let bytes = exchange(&mut s, addr.encode().unwrap()).await;
        let Resolved::Found {
            entity,
            kind:
                commonfabric_core_abi::resolve::Kind::Instance {
                    lineage: installed,
                    plan: hash,
                },
            ..
        } = ResolvedMessage::decode(&bytes).unwrap().result
        else {
            panic!("Root unavailable")
        };
        assert_eq!(installed, lineage);
        assert_ne!(entity, instance);
        assert_eq!(*root_id.get_or_insert(entity), entity);
        let space = id(10);
        let desc = Describe {
            space,
            instance: entity,
            request_id: 7,
        };
        let d = Described::decode(&exchange(&mut s, desc.encode().unwrap()).await).unwrap();
        let verb = d.exports.iter().find(|x| x.name == "add").unwrap();
        assert!(d.exports.iter().any(|x| x.rows.is_some()));
        let first = subscribe(&mut s, (space, entity), fixture::VIEW.0).await;
        let value = 42i64.to_le_bytes();
        let args = [
            1u32.to_le_bytes().as_slice(),
            &0u32.to_le_bytes(),
            &[2],
            &value,
        ]
        .concat();
        let mut m = event((space, entity), 27, SpaceVerbId::Leave, args, None);
        m.handler = verb.id;
        m.plan = Some(hash.0);
        if attempt == 0 {
            let frame = invoke(&mut s, m).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
            assert_eq!(frame.deltas.len(), 1);
            let delta = &frame.deltas[0];
            assert_eq!(delta.sub_id, fixture::VIEW.0);
            assert!(delta.delta.windows(8).any(|w| w == value));
            let window = ClientMessage::Window(WindowMessage {
                sub_id: fixture::VIEW.0,
                request_id: 8,
                window: ViewWindow {
                    cursor: vec![],
                    count: 1,
                },
            });
            let bytes = exchange(&mut s, window.encode().unwrap()).await;
            assert_eq!(
                FrameMessage::decode_batch(&bytes).unwrap().0.deltas[0].request_id,
                Some(8)
            );
            let end = ClientMessage::Unsubscribe(UnsubscribeMessage {
                sub_id: fixture::VIEW.0,
            });
            s.send(Message::Binary(end.encode().unwrap().into()))
                .await
                .unwrap();
            assert!(
                subscribe(&mut s, (space, entity), fixture::VIEW.0)
                    .await
                    .rows
                    .windows(8)
                    .any(|w| w == value)
            );
            commit(
                &mut s,
                (space, instance),
                28,
                SpaceVerb::Grant(person(2), Role::Reader),
            )
            .await;
            let mut reader = server.connect(2).await;
            subscribe(&mut reader, (space, instance), 2).await;
            subscribe(&mut reader, (space, entity), fixture::VIEW.0).await;
            commit(&mut s, (space, instance), 29, SpaceVerb::Revoke(person(2))).await;
            let (batch, ended) = FrameMessage::decode_batch(&receive(&mut reader).await).unwrap();
            assert!(batch.deltas.is_empty());
            assert_eq!(
                ended.iter().map(|e| e.sub_id).collect::<Vec<_>>(),
                [fixture::VIEW.0, 2]
            );
        } else {
            assert!(first.rows.windows(8).any(|w| w == value));
            let query = OutcomeQuery {
                request_id: 9,
                space_id: space,
                target: m.outcome_target().unwrap(),
                client_event_id: [27; 32],
            };
            let found = exchange(&mut s, query.encode().unwrap()).await;
            let SettledState::Found(receipt) = Settled::decode(&found).unwrap().state else {
                panic!("Missing durable receipt")
            };
            assert!(matches!(receipt.disposition, Disposition::Committed { .. }));
            let retry = invoke(&mut s, m).await;
            assert!(retry.deltas.is_empty());
            assert_eq!(retry.replies[0].kind, Outcome::Receipt(Box::new(receipt)));
        }
        server.stop().await;
    }
}

#[test]
fn t_space_6_shared_refusal_batches_match_the_row_client() {
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
    for (count, v) in corpus["spaces"]["batches"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let s = v.as_str().unwrap();
        let bytes = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
        assert_eq!(frame.deltas.len(), count);
        assert_eq!(
            ended,
            [RefusalMessage {
                seq: 4,
                sub_id: 3,
                request_id: 9,
                reason: Refusal::NotFound
            }]
        );
        assert_eq!(frame.encode_batch(8, &[(3, 9)]).unwrap(), bytes);
    }
}

#[tokio::test]
async fn t_space_9_startup_finishes_an_interrupted_delete() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let verb = SpaceVerb::Delete(target.0);
    let m = signed(&mut owner, target, 1, verb, 1).await;
    server.stop().await;

    // Stop at the core's durable settlement, before the directory publish.
    let data = sharded_path(&dir.path().join("directory/data"), target.0);
    {
        let store = Store::open(data.join("space.sqlite")).unwrap();
        let mut space = core::SpaceInstance::open(store, true).unwrap();
        let proof =
            commonfabric_core_abi::space::decode_evidence(m.evidence.as_ref().unwrap()).unwrap();
        space
            .invoke(
                &commonfabric_core_server::plans::ReviewCrypto,
                core::Session {
                    principal: PrincipalId(id(1)),
                    session_signing_key: id(1),
                    acts_for: false,
                },
                &m.client_event_id,
                verb,
                Some(&proof),
                now() as i64,
            )
            .unwrap();
        assert!(space.deleted());
    }
    let root = dir.path().join("directory");
    let untouched = dormant::neighbors(&root);
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    assert!(!data.exists());
    untouched();
    missing(&mut owner, server.addr, target).await;
    let reply = exchange(&mut owner, genesis(10, 1, 7).encode().unwrap()).await;
    assert_eq!(
        Created::decode(&reply).unwrap().result,
        CreateResult::Refused
    );
    server.stop().await;
}

#[tokio::test]
async fn t_space_12_restart_recovers_a_reviewed_grant_before_receipt_publication() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let m = signed(&mut owner, target, 1, grant(), 1).await;
    let site = m.outcome_target().unwrap();
    let digest = content_hash(&[id(1), site, [1; 32]].concat());
    let record = sharded_path(&dir.path().join("directory/data"), target.0)
        .join(format!("receipt-{}", hex(&digest)));

    let first = invoke(&mut owner, m.clone()).await;
    assert!(matches!(first.outcomes[0].kind, Outcome::Committed { .. }));
    server.stop().await;
    assert!(!record.exists());
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: site,
        client_event_id: [1; 32],
    };
    let found = exchange(&mut owner, query.encode().unwrap()).await;
    let SettledState::Found(receipt) = Settled::decode(&found).unwrap().state else {
        panic!()
    };
    assert!(matches!(receipt.disposition, Disposition::Committed { .. }));
    let changes = subscribe(&mut owner, target, 4).await;
    assert_eq!(changes.positions.space, 2);
    let retry = invoke(&mut owner, m).await;
    assert!(retry.deltas.is_empty());
    assert_eq!(retry.replies[0].kind, Outcome::Receipt(Box::new(receipt)));
    server.stop().await;
}
