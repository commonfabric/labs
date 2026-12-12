//! T-STORE-26 exercises source ownership, on-demand reads and interrupted saves.

use std::{collections::BTreeMap, fs, path::Path};

use commonfabric_core_ir::bundle::{SourceBundle, SourceManifest};
use commonfabric_core_ir::plan::{
    ExecutablePlan, LineageId, PlanHash, encode_executable, executable_hash,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::{
    binding::{Retention, SourceBundleRecord, SourceFiles, SourcePlan, Store, Work},
    park::{ParkSchedule, fault},
};

use super::{
    child_directory,
    fixture::{RELATION, admit, id, lifecycle, outcome, plan, row, submit, wake, wake_writer},
    kill_test_at,
};

fn bundle(bytes: Vec<u8>) -> SourceBundleRecord {
    SourceBundleRecord {
        bundle_hash: Sha256::digest(&bytes).into(),
        entry: "main.ts".into(),
        compiler_version: "compiler-1".into(),
        bytes,
    }
}

fn files() -> SourceFiles {
    SourceFiles {
        entry: "main.ts".into(),
        modules: BTreeMap::from([
            ("main.ts".into(), b"import './child.ts';\r\n".to_vec()),
            (
                "child.ts".into(),
                b"import './a.ts'; import './b.ts'; import './c.ts';".to_vec(),
            ),
            ("a.ts".into(), b"// a".to_vec()),
            ("b.ts".into(), b"// b".to_vec()),
            ("c.ts".into(), b"// c".to_vec()),
        ]),
        lock: b"saved-lock".to_vec(),
    }
}

fn child() -> ExecutablePlan {
    let mut sub = plan();
    sub.header.lineage = LineageId([9; 32]);
    sub
}

fn root(plan: &ExecutablePlan) -> SourcePlan<'_> {
    SourcePlan {
        plan,
        entry: "main.ts",
        export: "default",
        debug: None,
    }
}

fn hash(plan: &ExecutablePlan) -> PlanHash {
    executable_hash(plan).unwrap()
}

fn references(store: &Store) -> BTreeMap<[u8; 32], u64> {
    store
        .db()
        .query("SELECT hash, refs FROM blobs", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
        .into_iter()
        .collect()
}

fn reclaim(store: &mut Store) {
    for _ in 0..64 {
        let progress = store
            .retain_and_reclaim(Retention {
                keep_from: 0,
                now_ms: 1000,
                retry_window_ms: 100,
                vacuum_pages: 16,
            })
            .unwrap();
        if !progress.cleanup_pending && progress.free_pages == 0 {
            assert_eq!(store.wal_bytes().unwrap(), 0);
            return;
        }
    }
    panic!("Reclamation did not finish");
}

#[test]
fn one_bundle_per_compile_and_one_reference_per_plan() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let original = plan();
    let sub = child();
    let source = bundle(b"entry, imported module and lock".to_vec());
    let mut second = source.clone();
    second.compiler_version = "compiler-2".into();
    store
        .install_plan_with_source(&original, Some(&source))
        .unwrap();
    store.install_plan_with_source(&sub, Some(&second)).unwrap();
    store.install_plan_with_source(&sub, Some(&second)).unwrap();
    store.install_plan(&original).unwrap();
    assert_eq!(
        references(&store),
        BTreeMap::from([(source.bundle_hash, 2)])
    );
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    let changed = bundle(b"// edit\nentry, imported module and lock".to_vec());
    store
        .install_plan_with_source(&original, Some(&changed))
        .unwrap();
    reclaim(&mut store);
    assert_eq!(
        references(&store),
        BTreeMap::from([(source.bundle_hash, 1), (changed.bundle_hash, 1)])
    );
    for (plan, record) in [(&original, changed), (&sub, second)] {
        let saved = store.source_bundle(hash(plan)).unwrap().unwrap();
        assert_eq!(saved.bundle_hash, record.bundle_hash);
        assert_eq!(saved.entry, record.entry);
        assert_eq!(saved.compiler_version, record.compiler_version);
        assert_eq!(saved.bytes, record.bytes);
    }
}

#[test]
fn format_six_and_ir_address_the_same_manifest() {
    let mut files = files();
    for n in [31, 32, 255, 256, 1024] {
        files.modules.insert("x".repeat(n), vec![]);
    }
    for n in 0..8 {
        files.modules.insert(format!("é/{n}.ts"), vec![]);
    }
    let record = files.record("compiler").unwrap();
    let source = SourceBundle {
        entry: files.entry.clone(),
        modules: files
            .modules
            .iter()
            .map(|(name, bytes)| (name.clone(), String::from_utf8(bytes.clone()).unwrap()))
            .collect(),
        lock: Some(files.lock.clone()),
        debug_hash: Some([42; 32]),
    };
    assert_eq!(record.bundle_hash, source.hash().unwrap().0);
    let manifest = SourceManifest::decode(&record.bytes).unwrap();
    assert_eq!(manifest, source.manifest().unwrap());

    // Format 6 uses the MessagePack tuple with binary digests, including
    // when the map and paths cross the fixed-width length boundaries.
    let digest = |bytes: &[u8]| serde_bytes::ByteArray::<32>::new(Sha256::digest(bytes).into());
    let hashes: BTreeMap<_, _> = files
        .modules
        .iter()
        .map(|(path, bytes)| (path, digest(bytes)))
        .collect();
    let bytes = rmp_serde::to_vec(&(hashes, &files.entry, digest(&files.lock))).unwrap();
    assert_eq!(record.bytes, bytes);
}

#[test]
fn invalid_utf8_and_noncanonical_manifests_leave_no_blobs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let plan = plan();
    let mut files = files();
    let record = files.record("compiler").unwrap();
    let mut trailing = record.bytes.clone();
    trailing.push(0);
    assert!(
        store
            .install_plans_with_source(&[root(&plan)], &bundle(trailing), Some(&files))
            .is_err()
    );
    files.modules.insert("b.ts".into(), vec![0xff]);
    assert!(files.record("compiler").is_err());
    assert!(
        store
            .install_plans_with_source(&[root(&plan)], &record, Some(&files))
            .is_err()
    );
    assert!(references(&store).is_empty());
    assert!(store.retained_plans().unwrap().is_empty());
}

#[test]
fn two_manifests_share_four_of_five_modules_and_verify_every_digest() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let original = plan();
    let sub = child();
    let first = files();
    let record = first.record("compiler").unwrap();
    let plans = [
        root(&original),
        SourcePlan {
            plan: &sub,
            entry: "child.ts",
            export: "Child",
            debug: Some(b"debug"),
        },
    ];
    store
        .install_plans_with_source(&plans, &record, Some(&first))
        .unwrap();
    let saved = store.source_bundle(hash(&sub)).unwrap().unwrap();
    assert_eq!(saved.entry, "child.ts");
    assert_eq!(saved.export, "Child");
    assert_eq!(saved.debug.as_deref(), Some(b"debug".as_slice()));
    assert_eq!(saved.files, Some(first.clone()));
    assert_eq!(saved.bytes, record.bytes);
    let before = references(&store);
    assert_eq!(before.len(), 8);
    assert_eq!(before[&record.bundle_hash], 2);
    assert_eq!(before.values().sum::<u64>(), 9);
    let mut changed = first.clone();
    changed.modules.get_mut("b.ts").unwrap().push(b'!');
    assert!(
        store
            .install_plans_with_source(&plans, &record, Some(&changed))
            .is_err()
    );
    assert!(
        store
            .install_plan_with_source(&original, Some(&record))
            .is_err()
    );
    let mut bad = record.clone();
    bad.bundle_hash[0] ^= 1;
    assert!(
        store
            .install_plan_with_source(&original, Some(&bad))
            .is_err()
    );
    assert_eq!(references(&store), before);
    let next = changed.record("compiler").unwrap();
    store
        .install_plans_with_source(&plans[..1], &next, Some(&changed))
        .unwrap();
    reclaim(&mut store);
    let refs = references(&store);
    // Six module texts, one lock, two manifests and one debug section.
    assert_eq!(refs.len(), 10);
    for (name, bytes) in &first.modules {
        let key: [u8; 32] = Sha256::digest(bytes).into();
        assert_eq!(refs[&key], if name == "b.ts" { 1 } else { 2 });
    }
    assert_eq!(
        store.source_bundle(hash(&sub)).unwrap().unwrap().files,
        Some(first)
    );
    store
        .install_plans_with_source(&plans[1..], &next, Some(&changed))
        .unwrap();
    reclaim(&mut store);
    let refs = references(&store);
    assert_eq!(refs.len(), 8);
    assert_eq!(refs[&next.bundle_hash], 2);
    assert!(!refs.contains_key(&record.bundle_hash));
    assert_eq!(
        store.source_bundle(hash(&original)).unwrap().unwrap().files,
        Some(changed)
    );
}

#[test]
fn a_failed_sub_plan_rolls_back_the_schema_and_source_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let plan = plan();
    let old = bundle(b"old".to_vec());
    store.install_plan_with_source(&plan, Some(&old)).unwrap();
    let sub = child();
    let mut invalid = child();
    invalid.header.format_version = u32::MAX;
    let plans = [root(&plan), root(&sub), root(&invalid)];
    assert!(
        store
            .install_plans_with_source(&plans, &bundle(b"new".to_vec()), None)
            .is_err()
    );
    assert!(store.check_layout(&sub).is_err());
    assert_eq!(store.retained_plans().unwrap(), std::slice::from_ref(&plan));
    assert_eq!(
        store.source_bundle(hash(&plan)).unwrap().unwrap().bytes,
        old.bytes
    );
    assert_eq!(references(&store), BTreeMap::from([(old.bundle_hash, 1)]));
}

#[test]
fn replacing_a_comment_erases_the_old_source_and_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let plan = plan();
    let secret = b"// private comment 13059d6ca02b4da69d75b66b16cf2442\n";
    let old = bundle(secret.repeat(4096));
    let new = bundle(b"// public comment\n".to_vec());
    store.install_plan_with_source(&plan, Some(&old)).unwrap();
    store
        .write(|writer| writer.upsert(RELATION, &row(2, 0)))
        .unwrap();
    store.park().unwrap();
    let before = fs::read(&path).unwrap();
    assert!(before.windows(secret.len()).any(|w| w == secret));
    let mut store = Store::open(&path).unwrap();
    store.install_plan_with_source(&plan, Some(&new)).unwrap();
    assert_eq!(references(&store), BTreeMap::from([(new.bundle_hash, 1)]));
    reclaim(&mut store);
    assert!(fs::metadata(&path).unwrap().len() < before.len() as u64);
    for entry in fs::read_dir(dir.path()).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(!bytes.windows(secret.len()).any(|w| w == secret));
    }
    assert_eq!(
        store.source_bundle(hash(&plan)).unwrap().unwrap().bytes,
        new.bytes
    );
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|s| s.get(RELATION, &id(2)))
            .unwrap(),
        Some(row(2, 0))
    );
}

#[test]
fn a_damaged_module_fails_only_the_source_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let plan = plan();
    let files = files();
    store
        .install_plans_with_source(
            &[root(&plan)],
            &files.record("compiler").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE blobs SET bytes=x'00' WHERE bytes=?",
            [&files.modules["child.ts"]]
        )
        .unwrap(),
        1
    );
    drop(db);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.retained_plans().unwrap(), std::slice::from_ref(&plan));
    assert!(store.source_bundle(hash(&plan)).is_err());
}

#[test]
fn a_legacy_plan_migrates_on_a_read_lease_without_acquiring_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let plan = plan();
    store.install_plan(&plan).unwrap();
    assert_eq!(store.source_bundle(hash(&plan)).unwrap(), None);
    store.park().unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE plans RENAME TO newer;
         CREATE TABLE plans(hash BLOB PRIMARY KEY, executable BLOB NOT NULL) WITHOUT ROWID;
         INSERT INTO plans SELECT hash, executable FROM newer;
         DROP TABLE newer;
         UPDATE meta SET v=x'35' WHERE k='format';",
        )
        .unwrap();
    let mut space = lifecycle(&path, 1);
    let open = space.open_for_read(0, |_| Ok(())).unwrap();
    open.read(|snapshot| {
        assert_eq!(
            snapshot.plan_bytes(hash(&plan))?,
            Some(encode_executable(&plan)?)
        );
        assert_eq!(snapshot.source_bundle(hash(&plan))?, None);
        Ok(())
    })
    .unwrap();
    space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
    let mut store = Store::open(&path).unwrap();
    let record = bundle(b"source".to_vec());
    store
        .install_plan_with_source(&plan, Some(&record))
        .unwrap();
    assert_eq!(
        store.source_bundle(hash(&plan)).unwrap().unwrap().bytes,
        record.bytes
    );
}

fn reads(work: Work) -> (u64, u64, u64) {
    (work.pages_read, work.bytes_read, work.wal_validation_bytes)
}

#[derive(Debug)]
enum Source {
    Absent,
    Complete,
    Manifest,
}

fn observe(path: &Path, source: Source) -> Vec<(u64, u64, u64)> {
    let mut space = lifecycle(path, 16);
    let open = wake_writer(&mut space, path).unwrap();
    let plan = plan();
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: BTreeMap::from([("main.ts".into(), vec![b'x'; 512 * 1024])]),
        lock: b"lock".to_vec(),
    };
    match source {
        Source::Absent => open.install_plan(&plan).unwrap(),
        Source::Complete => open
            .install_plans_with_source(
                &[root(&plan)],
                &bundle(files.modules["main.ts"].clone()),
                None,
            )
            .unwrap(),
        Source::Manifest => open
            .install_plans_with_source(
                &[root(&plan)],
                &files.record("compiler").unwrap(),
                Some(&files),
            )
            .unwrap(),
    }
    space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
    let open = space.open_for_read(0, |_| Ok(())).unwrap();
    let mut work = vec![reads(open.take_work())];
    let (bytes, first) = open
        .read(|snapshot| snapshot.plan_bytes(hash(&plan)))
        .unwrap();
    assert_eq!(bytes.unwrap(), encode_executable(&plan).unwrap());
    work.push(reads(first));
    space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
    // Standalone open resets its counters immediately before returning.
    let store = Store::open_locked(path, None, false).unwrap();
    work.push(reads(store.take_work()));
    store.park().unwrap();
    let open = wake(&mut space, path).unwrap();
    work.push(reads(open.take_work()));
    let mut event = admit(open, b"verb");
    event.plan_hash = hash(&plan).0;
    assert_eq!(
        submit(open, vec![event], false, &[]).unwrap().outcomes,
        [(1, outcome())]
    );
    work.push(reads(open.take_work()));
    let (stored, fetch) = open
        .read(|snapshot| snapshot.source_bundle(hash(&plan)))
        .unwrap();
    match source {
        Source::Absent => assert_eq!(stored, None),
        Source::Complete => assert_eq!(stored.unwrap().bytes, files.modules["main.ts"]),
        Source::Manifest => assert_eq!(stored.unwrap().files, Some(files)),
    }
    if !matches!(source, Source::Absent) {
        assert!(fetch.bytes_read >= 512 * 1024);
    }
    eprintln!(
        "source={source:?}, reads={work:?}, fetch={:?}",
        reads(fetch)
    );
    work
}

#[test]
fn cold_open_wake_plan_read_and_event_read_no_source_pages() {
    let dir = tempfile::tempdir().unwrap();
    let plain = observe(&dir.path().join("plain.sqlite"), Source::Absent);
    assert_eq!(
        plain,
        observe(&dir.path().join("complete.sqlite"), Source::Complete)
    );
    assert_eq!(
        plain,
        observe(&dir.path().join("manifest.sqlite"), Source::Manifest)
    );
    assert!(plain[0].2 > 0, "Managed park keeps a restarted WAL");
    assert!(
        plain
            .iter()
            .all(|&(pages, bytes, _)| pages > 0 && bytes > 0)
    );
}

#[test]
#[ignore = "child entry point for interrupted source saves"]
fn save_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let mut store = Store::open(directory.join("space.sqlite")).unwrap();
    store
        .install_plan_with_source(&plan(), Some(&bundle(b"old".to_vec())))
        .unwrap();
    fault::arm();
    store
        .install_plans_with_source(
            &[root(&plan()), root(&child())],
            &bundle(b"new".to_vec()),
            None,
        )
        .unwrap();
    panic!("Missed the save crash point");
}

#[test]
fn a_kill_during_save_recovers_all_plans_and_links_together() {
    for point in ["before batch commit", "during WAL write", "during WAL sync"] {
        let dir = tempfile::tempdir().unwrap();
        kill_test_at("crash_tests::source::save_child", dir.path(), point);
        let store = Store::open(dir.path().join("space.sqlite")).unwrap();
        let committed = point == "during WAL sync";
        let expected = bundle(if committed { b"new" } else { b"old" }.to_vec());
        assert_eq!(
            store.source_bundle(hash(&plan())).unwrap().unwrap().bytes,
            expected.bytes
        );
        assert_eq!(
            store.source_bundle(hash(&child())).unwrap().is_some(),
            committed
        );
        assert_eq!(
            store.retained_plans().unwrap().contains(&child()),
            committed
        );
        assert_eq!(
            references(&store),
            BTreeMap::from([(expected.bundle_hash, if committed { 2 } else { 1 })])
        );
    }
}

#[test]
fn succession_is_ordered_by_install_and_adds_no_cold_wake_reads() {
    use commonfabric_core_ir::plan::Succession;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let lineage = plan().header.lineage;
    let mut store = Store::open(&path).unwrap();
    assert!(store.successions(lineage).unwrap().is_empty());
    let versions = [1, 2, 3].map(|version| {
        let mut next = plan();
        next.header.language_version = version;
        let source = bundle(vec![if version == 3 { 2 } else { 1 }]);
        store
            .install_plan_with_source(&next, Some(&source))
            .unwrap();
        (hash(&next), source.bundle_hash)
    });
    assert_eq!(store.succession_history(lineage).unwrap(), versions);
    let statement = |from: usize, to: usize| {
        Succession {
            lineage,
            predecessor_plan_hash: versions[from].0,
            successor_plan_hash: versions[to].0,
            bundle_hash: (versions[from].1 == versions[to].1).then_some(versions[from].1),
            signer: [7; 32],
        }
        .sign(|_| [to as u8; 64])
        .unwrap()
    };
    let links = [statement(0, 1), statement(1, 2)];
    assert!(store.record_succession(&statement(0, 2)).is_err());
    let mut wrong = links[1].clone();
    wrong.claim.bundle_hash = Some(versions[1].1);
    assert!(store.record_succession(&wrong).is_err());
    store.park().unwrap();

    let cold = || {
        let mut space = lifecycle(&path, 16);
        let work = reads(wake_writer(&mut space, &path).unwrap().take_work());
        space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        work
    };
    // Initialize the writer epoch before measuring either reopen.
    cold();
    Store::open(&path).unwrap().park().unwrap();
    let baseline = cold();
    let mut store = Store::open(&path).unwrap();
    for link in links.iter().rev() {
        store.record_succession(link).unwrap();
        store.record_succession(link).unwrap();
    }
    store.park().unwrap();
    eprintln!("Cold wake without signatures {baseline:?}");
    assert_eq!(cold(), baseline);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.successions(lineage).unwrap(), links);
    assert!(
        store
            .successions(child().header.lineage)
            .unwrap()
            .is_empty()
    );
    let bytes = store
        .db()
        .query(
            "SELECT statement FROM plan_history WHERE position = 1",
            [],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .unwrap();
    assert_eq!(bytes, [links[0].encode().unwrap()]);
}
