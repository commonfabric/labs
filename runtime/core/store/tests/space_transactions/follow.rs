//! Runs publication verbs through real admission and follow upgrades in
//! the transaction used for root cutover.

use super::*;
use commonfabric_core_identity::{
    MlDsa65Did,
    releases::{
        Action, PublicationStatement, Replacement, ReplacementMap, SignedStatement, Statement,
        UpgradeRecord,
    },
};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{
        EffectDef, EffectId, ExecutablePlan, ExportName, ExportVerb, FunctionId, HandlerId, Header,
        LabelExpr, ProfileHash, TypeId, VerbId, WorkCounts, executable_hash,
    },
};
use commonfabric_core_store::space::follow::{
    Audience, Material, Mode, Observation, Settings as FollowSettings, StandingScope, Status,
    Target as Home,
};

const LINEAGE: [u8; 32] = [8; 32];
const HOME: Home = Home {
    lineage: LINEAGE,
    source_space: [5; 32],
    publisher: PrincipalId([6; 32]),
};
const SETTINGS: FollowSettings = FollowSettings {
    mode: Mode::Review,
    hold_ms: u64::MAX,
    keeps_source: true,
};

fn follow(store: &mut Store) -> [u8; 32] {
    let admission = fresh(store, OWNER, 10, 1);
    submit(store, &event(&admission), |tx| {
        tx.record_follow(HOME, SETTINGS)?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    store.list_follows().unwrap()[0].follow_id
}

fn observation(installed_digest: Option<[u8; 32]>) -> Observation {
    Observation {
        target: HOME,
        installed_digest,
    }
}

fn upgrade(key: &SigningKey, id: [u8; 32], number: u64) -> SignedStatement {
    Statement::Upgrade(UpgradeRecord {
        server: key.did().clone(),
        space: MlDsa65Did::from_digest(SPACE),
        lineage: LINEAGE,
        number,
        follow_id: id,
        owner: MlDsa65Did::from_digest(OWNER.0),
        publisher: MlDsa65Did::from_digest(HOME.publisher.0),
        release_digest: [number as u8; 32],
        prior_plan: [11; 32],
        new_plan: [12; 32],
        reach: b"sink 3".to_vec(),
        difference: b"+sink 3".to_vec(),
        position: 2,
    })
    .sign(key)
    .unwrap()
}

#[test]
fn upgrade_record_and_plan_commit_together_or_neither_survives() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    store.prepare_instances().unwrap();
    let id = follow(&mut store);
    let key = SigningKey::from_seed(&[91; 32]);
    let audit = upgrade(&key, id, 1);
    use commonfabric_core_store::space::{
        follow::ReleaseAdmission,
        writer_audit::{SaveApproval, WriterChange, WriterChanges, WriterGrant},
    };
    let approval = ReleaseAdmission {
        record: audit.digest().unwrap(),
        revision: 2,
        actor: OWNER,
        owner_applied: true,
        provenance: None,
        changes: WriterChanges::V1(vec![WriterChange {
            relation: 1,
            field: Some(2),
            before: vec![WriterGrant::Reviewed(3)],
            after: vec![WriterGrant::Paired {
                handler: 3,
                action: "Send".into(),
                surface: "Room".into(),
                integrity: vec!["Room".into()],
            }],
        }]),
    };
    let mut damaged = approval.changes.encode().unwrap();
    assert!(WriterChanges::decode(&damaged).unwrap() == approval.changes);
    damaged.push(0);
    assert!(WriterChanges::decode(&damaged).is_err());

    // The approval of a save is read back as it was written. One without a
    // revision, and one with a byte after it, is no approval.
    let save = |revision| SaveApproval {
        prior: Some([12; 32]),
        revision,
        provenance: None,
        changes: approval.changes.clone(),
    };
    let mut bytes = save(1).encode().unwrap();
    assert!(SaveApproval::decode(&bytes).unwrap() == save(1));
    assert!(SaveApproval::decode(&save(0).encode().unwrap()).is_err());
    bytes.push(0);
    assert!(SaveApproval::decode(&bytes).is_err());
    let candidate = Instance {
        id: Id::from_bytes([30; 32]),
        plan: PlanHash([12; 32]),
        owner: None,
        lineage: LineageId(LINEAGE),
    };
    let lookup = |store: &Store| {
        store
            .reader()
            .unwrap()
            .read(|s| s.instance(candidate.id))
            .unwrap()
    };
    let mut wrong = audit.clone();
    wrong.signature[0] ^= 1;
    assert!(
        store
            .write(|w| {
                w.install_root_candidate(candidate)?;
                let _ = w.record_upgrade_record(key.did(), &wrong, observation(None));
                Ok(())
            })
            .is_err()
    );
    assert!(lookup(&store).is_none());
    assert!(
        store
            .write(|w| {
                w.advance_with_admission(
                    key.did(),
                    &audit,
                    observation(None),
                    Some(approval.clone()),
                )?;
                w.install_root_candidate(candidate)?;
                Err::<(), _>(Error::Format("Abort after cutover"))
            })
            .is_err()
    );
    assert!(lookup(&store).is_none());
    assert!(store.list_upgrade_records(id).unwrap().is_empty());
    assert_eq!(store.list_follows().unwrap()[0].installed_number, 0);
    assert_eq!(store.follow_history().unwrap().admissions().count(), 0);
    let mut wrong = approval.clone();
    wrong.record[0] ^= 1;
    assert!(
        store
            .write(|w| w.advance_with_admission(key.did(), &audit, observation(None), Some(wrong)))
            .is_err()
    );
    assert_eq!(store.follow_history().unwrap().admissions().count(), 0);
    store
        .write(|w| {
            w.install_root_candidate(candidate)?;
            w.advance_with_admission(key.did(), &audit, observation(None), Some(approval.clone()))
        })
        .unwrap();
    assert_eq!(lookup(&store), Some(candidate));
    assert_eq!(
        store.follow_history().unwrap().admissions().next(),
        Some(&approval)
    );
    assert!(store.list_upgrade_records(id).unwrap() == [audit]);
    let installed = store.list_follows().unwrap()[0];
    assert_eq!(installed.installed_digest, Some([1; 32]));
    assert!(installed.conflicts(None));
    assert!(installed.conflicts(Some([7; 32])));
    assert!(!installed.holds(USER));
    for (n, observed) in [(1, Some([1; 32])), (2, None), (2, Some([7; 32]))] {
        let record = upgrade(&key, id, n);
        assert!(
            store
                .write(|w| w.advance_follow_installed(key.did(), &record, observation(observed)))
                .is_err()
        );
    }
    let handed_over = Observation {
        target: Home {
            publisher: USER,
            ..HOME
        },
        installed_digest: Some([1; 32]),
    };
    let next = upgrade(&key, id, 2);
    assert!(
        store
            .write(|w| w.advance_follow_installed(key.did(), &next, handed_over))
            .is_err()
    );
    assert_eq!(store.list_follows().unwrap(), [installed]);
    assert_eq!(store.list_upgrade_records(id).unwrap().len(), 1);
}

#[test]
fn restore_and_recovery_keep_later_installations_and_withdrawals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let backup = dir.path().join("backup.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    let early = store.follow_history().unwrap();
    store.park().unwrap();
    fs::copy(&path, &backup).unwrap();
    let mut store = Store::open(&path).unwrap();
    let key = SigningKey::from_seed(&[32; 32]);
    for (n, observed) in [(2, None), (u64::MAX, Some([2; 32]))] {
        let record = upgrade(&key, id, n);
        store
            .write(|w| w.advance_follow_installed(key.did(), &record, observation(observed)))
            .unwrap();
    }
    let backward = upgrade(&key, id, 3);
    assert!(
        store
            .write(|w| w.advance_follow_installed(
                key.did(),
                &backward,
                observation(Some([255; 32]))
            ))
            .is_err()
    );
    assert!(store.restore_follows(&early).is_err());
    let admission = fresh(&mut store, OWNER, 6, 2);
    let mut call = event(&admission);
    call.review = Some(review(&mut store, &admission, 21));
    recover_event(&mut store, 0, &call, |_| Value::Unit.into()).unwrap();
    assert_eq!(store.list_follows().unwrap()[0].installed_number, u64::MAX);
    store.write(|w| w.unfollow_lineage(LINEAGE)).unwrap();
    let history = store.follow_history().unwrap();
    let mut restored = Store::open(&backup).unwrap();
    restored.restore_follows(&history).unwrap();
    restored.restore_follows(&history).unwrap();
    restored.park().unwrap();
    let mut restored = Store::open(&backup).unwrap();
    assert_eq!(
        restored.list_follows().unwrap(),
        store.list_follows().unwrap()
    );
    assert_eq!(
        restored.list_follows().unwrap()[0].status,
        Status::Unfollowed
    );
    assert_eq!(restored.list_upgrade_records(id).unwrap().len(), 2);
    assert!(!restored.is_lineage_followed(LINEAGE).unwrap());
    assert!(restored.restore_follows(&early).is_err());
    assert!(
        Store::open_in_memory()
            .unwrap()
            .restore_follows(&history)
            .is_err()
    );
}

#[test]
fn standing_follow_backfills_and_covers_only_readable_references_in_scope() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    store
        .set_member(Subject::Principal(USER), Some(Role::Writer))
        .unwrap();
    let denied = fresh(&mut store, USER, 11, 1);
    assert!(
        submit(&mut store, &event(&denied), |tx| {
            tx.record_follow(HOME, SETTINGS)?;
            Ok(Value::Unit.into())
        })
        .is_err()
    );
    assert!(store.list_follows().unwrap().is_empty());
    let admission = fresh(&mut store, OWNER, 11, 2);
    let mut call = event(&admission);
    let proof = Provenance {
        delegate: USER,
        delegation_ids: vec![[3; 16]],
    };
    call.provenance = Some(&proof);
    let scope = StandingScope {
        publisher: Some(HOME.publisher),
        source_space: Some(HOME.source_space),
    };
    submit(&mut store, &call, |tx| {
        tx.record_standing_follow(scope, SETTINGS, &[HOME])?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    store
        .set_member(Subject::Principal(USER), Some(Role::Owner))
        .unwrap();
    store.set_member(Subject::Principal(OWNER), None).unwrap();
    let next = Home {
        lineage: [9; 32],
        ..HOME
    };
    store
        .write(|w| {
            assert!(w.follow_reference(HOME, 2, 101)?.is_none());
            assert!(
                w.follow_reference(
                    Home {
                        publisher: USER,
                        ..next
                    },
                    2,
                    101
                )?
                .is_none()
            );
            assert!(
                w.follow_reference(
                    Home {
                        source_space: [10; 32],
                        ..next
                    },
                    2,
                    101
                )?
                .is_none()
            );
            assert!(w.follow_reference(next, 2, 101)?.is_some());
            Ok(())
        })
        .unwrap();
    let follows = store.list_follows().unwrap();
    assert_eq!(follows.len(), 2);
    for f in &follows {
        assert_eq!(f.origin.owner, OWNER);
        assert_eq!(f.origin.delegate, Some(USER));
        assert!(f.holds(HOME.publisher));
        assert_eq!(f.settings, SETTINGS);
    }
    let admission = fresh(&mut store, USER, 12, 3);
    submit(&mut store, &event(&admission), |tx| {
        tx.unfollow_lineage(LINEAGE)?;
        tx.unfollow_standing()?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    assert!(!store.is_lineage_followed(LINEAGE).unwrap());
    assert!(store.is_lineage_followed(next.lineage).unwrap());
    assert_eq!(
        store.list_standing_follows().unwrap()[0].status,
        Status::Unfollowed
    );
    assert_eq!(
        store.write(|w| w.follow_reference(HOME, 3, 102)).unwrap(),
        None
    );
    let admission = fresh(&mut store, USER, 10, 4);
    submit(&mut store, &event(&admission), |tx| {
        tx.record_follow(next, SETTINGS)?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    let current = store.list_follows().unwrap();
    assert_eq!(current[1].status, Status::Unfollowed);
    assert_ne!(current[1].follow_id, current[2].follow_id);
    assert_eq!(current[2].origin.owner, USER);
}

fn plan(lineage: [u8; 32], sink: u32, verb: u32) -> ExecutablePlan {
    let mut plan = ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LineageId(lineage),
        },
        types: vec![],
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    };
    plan.effects.insert(
        EffectId(sink),
        EffectDef {
            sink: "post".into(),
            request: FunctionId(0),
            response: TypeId(0),
            repeatable: false,
            receiver: HandlerId(0),
            request_label: LabelExpr::Dynamic,
        },
    );
    plan.interface.verbs.insert(
        VerbId(verb),
        ExportVerb {
            name: ExportName {
                current: "add".into(),
                former: Default::default(),
            },
            handler: HandlerId(0),
            argument_row_type: TypeId(0),
            result: TypeId(0),
            effects: Default::default(),
            caller_requirements: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
    plan
}

fn statement(
    key: &SigningKey,
    number: u64,
    previous: Option<&SignedStatement>,
    action: Action,
) -> SignedStatement {
    Statement::Publication(PublicationStatement {
        publisher: key.did().clone(),
        source_space: MlDsa65Did::from_digest(SPACE),
        lineage: LINEAGE,
        number,
        previous: previous.map(|p| p.digest().unwrap()),
        chain: vec![],
        action,
    })
    .sign(key)
    .unwrap()
}

fn publish(
    store: &mut Store,
    id: u8,
    key: &SigningKey,
    first: bool,
    signed: &SignedStatement,
    material: Material<'_>,
) -> Result<()> {
    let admission = fresh(store, PrincipalId(key.did().digest()), 13, id);
    submit(store, &event(&admission), |tx| {
        if first {
            tx.publish_lineage(Audience::Members, signed, material)?;
        } else {
            tx.record_release_statement(signed, material)?;
        }
        Ok(Value::Unit.into())
    })
}

#[test]
fn publication_checks_the_root_and_each_subplan_before_retaining_a_release() -> Result<()> {
    use commonfabric_core_ir::plan::encode_executable;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("publication.sqlite");
    let mut store = Store::open(&path)?;
    owner(&mut store);
    let key = SigningKey::from_seed(&[20; 32]);
    store.set_member(
        Subject::Principal(PrincipalId(key.did().digest())),
        Some(Role::Owner),
    )?;
    let root = plan(LINEAGE, 1, 2);
    let child = plan([9; 32], 3, 4);
    store.install_plan(&root)?;
    store.install_plan(&child)?;
    let running = [executable_hash(&root)?, executable_hash(&child)?];
    let signed = statement(
        &key,
        1,
        None,
        Action::Release {
            plan: running[0].0,
            subplans: vec![running[1].0],
            lock: content_hash(b"lock"),
            bundle: None,
            revision: 1,
            base: 0,
            issued_at_ms: 5,
        },
    );
    let material = || Material::Release {
        running: &running,
        lock: b"lock",
    };
    for (index, installed) in [&root, &child].into_iter().enumerate() {
        let replace = |bytes| {
            Connection::open(&path)?.execute(
                "UPDATE plans SET executable=? WHERE hash=?",
                rusqlite::params![bytes, running[index].0],
            )
        };
        let other = plan(installed.header.lineage.0, 5, 6);
        assert_eq!(replace(encode_executable(&other)?)?, 1);
        assert!(matches!(
            publish(&mut store, 1 + index as u8, &key, true, &signed, material()),
            Err(Error::Format("Retained plan hash mismatch"))
        ));
        assert!(!store.has_publication(LINEAGE)?);
        assert!(store.list_release_statements(LINEAGE)?.is_empty());
        assert_eq!(replace(encode_executable(installed)?)?, 1);
    }
    publish(&mut store, 3, &key, true, &signed, material())?;
    assert!(store.has_publication(LINEAGE)?);
    Ok(())
}

#[test]
fn publication_keeps_history_across_deprecation_and_changes_publisher_only_by_handover() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    let a = SigningKey::from_seed(&[20; 32]);
    let b = SigningKey::from_seed(&[21; 32]);
    for key in [&a, &b] {
        store
            .set_member(
                Subject::Principal(PrincipalId(key.did().digest())),
                Some(Role::Owner),
            )
            .unwrap();
    }
    let current = plan(LINEAGE, 1, 2);
    let next = plan([9; 32], 3, 4);
    let hash = executable_hash(&current).unwrap();
    let bundle = commonfabric_core_store::binding::SourceBundleRecord {
        bundle_hash: content_hash(b"source"),
        entry: "entry.ts".into(),
        compiler_version: "test".into(),
        bytes: b"source".to_vec(),
    };
    store
        .install_plan_with_source(&current, Some(&bundle))
        .unwrap();
    assert!(!store.has_publication(LINEAGE).unwrap());
    let release = Action::Release {
        plan: hash.0,
        subplans: vec![],
        lock: content_hash(b"lock"),
        bundle: Some(bundle.bundle_hash),
        revision: 1,
        base: 0,
        issued_at_ms: 5,
    };
    let running = [hash];
    let source = || Material::Release {
        running: &running,
        lock: b"lock",
    };
    let first = statement(&a, 1, None, release.clone());
    assert!(publish(&mut store, 1, &b, true, &first, source()).is_err());
    assert!(
        publish(
            &mut store,
            2,
            &a,
            true,
            &first,
            Material::Release {
                running: &[],
                lock: b"lock"
            }
        )
        .is_err()
    );
    assert!(!store.has_publication(LINEAGE).unwrap());
    publish(&mut store, 3, &a, true, &first, source()).unwrap();
    assert!(store.has_publication(LINEAGE).unwrap());
    assert!(publish(&mut store, 4, &a, true, &first, source()).is_err());
    let skipped = statement(&a, 3, Some(&first), release.clone());
    assert!(publish(&mut store, 5, &a, false, &skipped, source()).is_err());
    let duplicate = statement(&a, 1, Some(&first), release.clone());
    assert!(publish(&mut store, 6, &a, false, &duplicate, source()).is_err());
    let map = ReplacementMap {
        publisher: a.did().clone(),
        number: 1,
        sinks: vec![(1, 3)],
        verbs: vec![(2, 4)],
    };
    assert_eq!(map.paired_sink(1), Some(3));
    assert_eq!(map.paired_sink(2), None);
    assert_eq!(map.paired_verb(2), Some(4));
    assert_eq!(map.paired_verb(1), None);
    let deprecate = |map| {
        statement(
            &a,
            1,
            Some(&first),
            Action::Deprecate {
                note: "new edition".into(),
                replacement: Some(Replacement {
                    source_space: MlDsa65Did::from_digest(SPACE),
                    lineage: next.header.lineage.0,
                    map: Some(map),
                }),
            },
        )
    };
    let crossed = deprecate(ReplacementMap {
        sinks: vec![(1, 4)],
        ..map.clone()
    });
    assert!(
        publish(
            &mut store,
            7,
            &a,
            false,
            &crossed,
            Material::Replacement(&next)
        )
        .is_err()
    );
    let undeclared = deprecate(ReplacementMap {
        verbs: vec![(99, 4)],
        ..map.clone()
    });
    assert!(
        publish(
            &mut store,
            8,
            &a,
            false,
            &undeclared,
            Material::Replacement(&next)
        )
        .is_err()
    );
    assert!(!store.list_publications().unwrap()[0].deprecated);
    let deprecated = deprecate(map);
    publish(
        &mut store,
        9,
        &a,
        false,
        &deprecated,
        Material::Replacement(&next),
    )
    .unwrap();
    let hand = statement(
        &a,
        1,
        Some(&deprecated),
        Action::HandOver {
            successor: b.did().clone(),
        },
    );
    publish(&mut store, 10, &a, false, &hand, Material::None).unwrap();
    let invalid = statement(&a, 2, Some(&hand), release.clone());
    assert!(publish(&mut store, 11, &a, false, &invalid, source()).is_err());
    let second = statement(&b, 2, Some(&hand), release);
    publish(&mut store, 12, &b, false, &second, source()).unwrap();
    let retract = statement(
        &b,
        2,
        Some(&second),
        Action::Retract {
            target: 1,
            reason: "obsolete".into(),
            issued_at_ms: 7,
        },
    );
    publish(&mut store, 13, &b, false, &retract, Material::None).unwrap();
    let publication = store.list_publications().unwrap()[0];
    assert_eq!(publication.publisher, PrincipalId(b.did().digest()));
    assert_eq!(publication.audience, Audience::Members);
    assert!(publication.deprecated);
    assert_eq!(publication.number, 2);
    let records = store.list_release_statements(LINEAGE).unwrap();
    assert_eq!(records.len(), 5);
    for (r, s) in records
        .iter()
        .zip([first, deprecated, hand, second, retract])
    {
        assert_eq!(r.recorded_at_ms, 100);
        assert_eq!(r.bytes, s.encode().unwrap());
    }
}

#[test]
fn active_follow_guards_saves_and_unfollow_restores_them() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    follow(&mut store);
    let next = plan(LINEAGE, 1, 2);
    assert!(store.install_plan(&next).is_err());
    store.write(|w| w.unfollow_lineage(LINEAGE)).unwrap();
    store.install_plan(&next).unwrap();
}

/// Runs in the isolated directory of the memory-pager test.
pub(super) fn memory_round_trip() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    let key = SigningKey::from_seed(&[15; 32]);
    let signed = upgrade(&key, id, 1);
    store
        .write(|w| {
            w.record_upgrade_record(key.did(), &signed, observation(None))?;
            w.mark_replacement_applied(id)?;
            w.record_standing_follow(
                commonfabric_core_store::space::follow::Origin {
                    owner: OWNER,
                    position: 2,
                    delegate: None,
                    recorded_at_ms: 100,
                },
                StandingScope::default(),
                SETTINGS,
                &[],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(store.list_follows().unwrap()[0].replacement_applied);
    assert_eq!(store.list_standing_follows().unwrap().len(), 1);
    assert_eq!(store.list_upgrade_records(id).unwrap().len(), 1);
    assert!(store.list_publications().unwrap().is_empty());
    assert!(store.list_release_statements(LINEAGE).unwrap().is_empty());
    assert_eq!(store.wal_bytes().unwrap(), 0);
    assert_eq!(store.take_work().bytes_written, 0);
    store.park().unwrap();
}

#[test]
fn release_schema_needs_the_same_transaction_and_the_exact_signed_plan() {
    use commonfabric_core_store::space::follow::ReleaseInstall;
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    let server = SigningKey::from_seed(&[91; 32]);
    let next = plan(LINEAGE, 1, 2);
    let hash = executable_hash(&next).unwrap();
    let install = |digest| ReleaseInstall {
        number: 1,
        prior: [0; 32],
        digest,
        restored_position: None,
        migration: None,
        evidence: None,
    };
    for attempt in 0..3 {
        let admission = fresh(&mut store, OWNER, 11, 2 + attempt);
        let result = submit(&mut store, &event(&admission), |tx| {
            let Statement::Upgrade(mut record) = upgrade(&server, id, 1).statement else {
                unreachable!()
            };
            record.prior_plan = [0; 32];
            record.new_plan = hash.0;
            record.position = tx.positions.space_position;
            let signed = Statement::Upgrade(record).sign(&server).unwrap();
            let digest = signed.digest().unwrap();
            tx.writer
                .advance_follow_installed(server.did(), &signed, observation(None))?;
            if attempt == 0 {
                tx.install_release(&plan(LINEAGE, 3, 4), install(digest))?;
            }
            tx.install_release(&next, install(digest))?;
            if attempt == 1 {
                tx.install_release(&next, install(digest))?;
            }
            Ok(Value::Unit.into())
        });
        assert_eq!(result.is_ok(), attempt == 2);
        assert_eq!(
            store.list_upgrade_records(id).unwrap().len(),
            usize::from(attempt == 2)
        );
        assert_eq!(
            store
                .reader()
                .unwrap()
                .read(|s| s.plan_bytes(hash))
                .unwrap()
                .is_some(),
            attempt == 2
        );
        assert!(store.install_plan(&next).is_err());
    }
}

#[test]
fn reference_registration_and_scoped_follow_commit_together() {
    use commonfabric_core_store::instances::PatternReference;
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    store.prepare_instances().unwrap();
    let next = plan(LINEAGE, 1, 2);
    store.install_plan(&next).unwrap();
    let admission = fresh(&mut store, OWNER, 10, 1);
    submit(&mut store, &event(&admission), |tx| {
        tx.record_standing_follow(
            StandingScope {
                publisher: Some(HOME.publisher),
                source_space: Some(HOME.source_space),
            },
            SETTINGS,
            &[],
        )?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    store.set_reference_publisher(std::sync::Arc::new(|home, lineage, actor| {
        assert_eq!((home, lineage, actor), (HOME.source_space, LINEAGE, OWNER));
        Some((HOME.publisher, 123))
    }));
    let r = PatternReference {
        home: HOME.source_space,
        lineage: LINEAGE,
        hash: executable_hash(&next).unwrap().0,
        inputs: Default::default(),
    };
    assert!(
        store
            .write(|w| {
                w.register_pattern(&r)?;
                assert!(w.is_lineage_followed(LINEAGE)?);
                Err::<(), _>(Error::Format("Abort registration"))
            })
            .is_err()
    );
    assert!(store.reference_homes().unwrap().is_empty());
    assert!(store.list_follows().unwrap().is_empty());
    store.write(|w| w.register_pattern(&r)).unwrap();
    let f = store.list_follows().unwrap()[0];
    assert_eq!(
        (f.target, f.origin.owner, f.settings),
        (HOME, OWNER, SETTINGS)
    );
    store.write(|w| w.unfollow_lineage(LINEAGE)).unwrap();
    store.write(|w| w.register_pattern(&r)).unwrap();
    assert!(!store.is_lineage_followed(LINEAGE).unwrap());
    assert_eq!(store.list_standing_follows().unwrap().len(), 1);
}

/// FOLLOW-24. A comparison without a number gets one more attempt. Each
/// server can still read its own record after the other writes a refusal.
#[test]
fn a_refusal_without_a_comparison_survives_a_retry_by_a_new_server() {
    use commonfabric_core_store::space::follow::Refusal;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    let release = [4u8; 32];
    drop(store);

    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE release_refusals(
            follow_id BLOB PRIMARY KEY, release BLOB, reason TEXT,
            changes BLOB, difference BLOB) WITHOUT ROWID",
    )
    .unwrap();
    let write = "INSERT OR REPLACE INTO release_refusals VALUES(?,?,?,NULL,NULL)";
    db.execute(write, rusqlite::params![id, release, "earlier"])
        .unwrap();
    drop(db);

    let mut store = Store::open(&path).unwrap();
    assert!(store.release_refusal(id, release, 1).unwrap().is_none());
    let refusal = Refusal {
        reason: "current".into(),
        changes: None,
        difference: None,
    };
    store.refuse_release(id, release, 1, refusal).unwrap();
    drop(store);

    let db = Connection::open(&path).unwrap();
    let read = "SELECT reason FROM release_refusals WHERE follow_id=? AND release=?";
    let reason: String = db.query_row(read, [id, release], |r| r.get(0)).unwrap();
    assert_eq!(reason, "earlier");
    db.execute(write, rusqlite::params![id, release, "retry"])
        .unwrap();
    drop(db);
    let store = Store::open(&path).unwrap();
    let refusal = store.release_refusal(id, release, 1).unwrap().unwrap();
    assert_eq!(refusal.reason, "current");
}

#[test]
fn a_refusal_holds_for_one_follow_and_release_until_a_later_comparison() {
    use commonfabric_core_store::space::follow::Refusal;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    let refusal = |reason: &str| Refusal {
        reason: reason.into(),
        changes: Some(vec![1]),
        difference: Some(vec![2]),
    };
    store
        .refuse_release(id, [4; 32], 2, refusal("guard"))
        .unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert!(store.release_refusal(id, [5; 32], 2).unwrap().is_none());
    assert!(
        store
            .release_refusal([3; 32], [4; 32], 2)
            .unwrap()
            .is_none()
    );
    assert!(store.release_refusal(id, [4; 32], 3).unwrap().is_none());
    // A server that went back to an earlier version keeps the refusal too.
    for comparison in [1, 2] {
        let r = store
            .release_refusal(id, [4; 32], comparison)
            .unwrap()
            .unwrap();
        assert_eq!(r.reason, "guard");
        assert_eq!(r.changes, Some(vec![1]));
        assert_eq!(r.difference, Some(vec![2]));
    }
    store
        .refuse_release(id, [4; 32], 3, refusal("again"))
        .unwrap();
    let r = store.release_refusal(id, [4; 32], 3).unwrap().unwrap();
    assert_eq!(r.reason, "again");
    assert!(store.list_upgrade_records(id).unwrap().is_empty());
}

#[test]
fn sequencer_restores_the_complete_space_including_private_projections_and_delivery() -> Result<()>
{
    use commonfabric_core_ir::plan::{
        FieldDef, FieldId, FieldType, RelationDef, RelationId, RelationSource, RowKind, Scope,
        StorageClass, TypeDef,
    };
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{
        binding::{Row, RowLabels, SourceFiles, SourceInstall, SourcePlan},
        kept::{Definition, Element},
        schema::{Index, RelationKey},
        sequencer::{OutboxEntry, RuleFiring},
    };

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("live.sqlite");
    let copy = dir.path().join("copy.sqlite");
    let mut store = Store::open(&source)?;
    owner(&mut store);
    store.prepare_instances()?;
    let publisher = SigningKey::from_seed(&[20; 32]);
    store.set_member(
        Subject::Principal(PrincipalId(publisher.did().digest())),
        Some(Role::Owner),
    )?;
    let invite = fresh(&mut store, OWNER, 5, 1);
    let evidence = review(&mut store, &invite, 8);
    store.park()?;
    fs::copy(&source, &copy).unwrap();
    let mut store = Store::open(&source)?;
    let mut previous = None;
    let mut checkpoint = |store: &Store, batch| -> Result<_> {
        let mut dest = Store::open(&copy)?;
        if !matches!(previous, Some((last, _)) if last == batch) {
            previous = Some((
                batch,
                commonfabric_core_store::sequencer::SequencerState::open(
                    &mut dest,
                    Default::default(),
                )?,
            ));
        }
        let state = &mut previous.as_mut().unwrap().1;
        assert!(state.holds(&dest)?);
        let report = store.read(|s| {
            Sequencer::resume(&mut dest, state).replay_batch(
                s,
                0,
                batch,
                &mut |_, _, _| panic!("unexpected handler"),
                Default::default(),
            )
        })?;
        dest.park()?;
        equivalent(&source, &copy)?;
        Ok(report)
    };

    let mut executable = plan(LINEAGE, 1, 2);
    let key = RelationKey {
        lineage: LineageId(LINEAGE),
        relation: RelationId(1),
    };
    let ty = FieldType {
        ty: TypeId(1),
        optional: false,
        requires_integrity: None,
    };
    executable.types = vec![
        TypeDef::Row {
            fields: [(FieldId(1), ty.clone())].into(),
        },
        TypeDef::Int,
    ];
    executable.relations.insert(
        key.relation,
        RelationDef {
            row_type: TypeId(0),
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: [(
                FieldId(1),
                FieldDef {
                    ty,
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )]
            .into(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
            source: RelationSource::Stored,
        },
    );
    let hash = executable_hash(&executable)?;
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), b"export const Entry = 1;".to_vec())].into(),
        lock: b"lock".to_vec(),
    };
    let plans = [SourcePlan {
        plan: &executable,
        entry: &files.entry,
        export: "Entry",
        debug: None,
    }];
    let record = files.record("build-17")?;
    let config = AdmissionConfig::default();
    let block = IngressReservations::open(&mut store, config.block_size, 0, |_| Ok(()))?
        .take_block(&mut store)?;
    let Admission::New(save) = ReadAdmission::open(&store, config, block)?
        .admit(OWNER, target(0), None, 100, 100)?
        .unwrap()
    else {
        panic!()
    };
    let receipt = commonfabric_core_store::kept::SaveReceipt::new(&Element {
        id: Id::from_bytes(content_hash(&1u64.to_le_bytes())),
        position: 1,
        existence: 0,
        fields: [
            (1, Value::Bytes(record.bundle_hash.to_vec())),
            (2, Value::Bytes(files.lock.clone())),
        ]
        .into(),
        field_labels: Default::default(),
        text: Default::default(),
    })?;
    let install = SourceInstall::with_receipt(save, 100, &plans, &record, &files, Some(receipt))?;
    Sequencer::open(&mut store, Default::default())?.save_source(install, None)?;

    checkpoint(&store, 1)?;
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(publisher.did().to_string())]],
                ..Default::default()
            })
        })
        .unwrap();
    assert_ne!(class, 0);
    let id = Id::from_bytes([22; 32]);
    let create = fresh(&mut store, OWNER, 9, 3);
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.rule_firings.push(RuleFiring {
        source_ingress: create.ingress(),
        rule: 8,
        ingress: create.ingress() + 1,
        principal: OWNER.0,
        target: target(12).encode(),
    });
    overlay.outbox.push(OutboxEntry {
        idempotency_key: [31; 32],
        sink: b"post".to_vec(),
        payload: b"queued".to_vec(),
        label: class,
        principal: OWNER.0,
        expires_at_ms: 500,
    });
    let live = Sequencer::open(&mut store, Default::default())?.submit_space(
        &event(&create),
        overlay,
        Default::default(),
        |tx| {
            let w = tx.writer;
            w.create_instance(
                Instance {
                    id,
                    plan: hash,
                    lineage: key.lineage,
                    owner: None,
                },
                &Default::default(),
            )?;
            w.label_instance(id, class)?;
            w.insert_installation(key.lineage, b"installed")?;
            for n in [33, 34] {
                w.upsert(
                    key,
                    &Row {
                        id: [n; 32],
                        partition: 0,
                        owner: *id.as_bytes(),
                        issuer: None,
                        expiry: None,
                        version: 1,
                        occurrence: None,
                        labels: RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                        fields: [(1, Value::Int(42))].into(),
                        field_labels: [(1, class)].into(),
                        reference_labels: Default::default(),
                        visibility: [(Index::Owner, class)].into(),
                    },
                )?;
            }
            w.initialize_root(Some(OWNER))?;
            w.set_root(Some(id))?;
            assert!(w.root_event(OWNER, &[42; 32], Some(id))?);
            tx.record_admin(AdminChange::Instantiate {
                id: *id.as_bytes(),
                lineage: LINEAGE,
                root: true,
                delegate: None,
            })?;
            Ok(Value::Bytes(id.as_bytes().to_vec()).into())
        },
    )?;
    let report = checkpoint(&store, 2)?;
    assert_eq!(report.rule_firings, live.rule_firings);
    assert_eq!(report.outbox, live.outbox);
    let project = |tx: &SpaceTransaction<'_, '_>, relation, bytes: Vec<u8>| {
        tx.writer.publish_projection(
            &Definition {
                key: RelationKey {
                    lineage: LineageId(*b"commonfabric-space-instance-v001"),
                    relation: RelationId(relation),
                },
                indexes: Default::default(),
            },
            &[Element {
                id: Id::from_bytes(content_hash(&bytes)),
                position: tx.positions.batch,
                existence: class,
                fields: [(1, Value::Bytes(bytes))].into(),
                field_labels: [(1, class)].into(),
                text: Default::default(),
            }],
        )
    };
    let branch = fresh(&mut store, OWNER, 13, 4);
    submit(&mut store, &event(&branch), |tx| {
        tx.writer.fork_branch(100, 2)?;
        project(tx, 2, b"branch image".to_vec())?;
        tx.record_admin(AdminChange::Branch { id: 100, base: 2 })?;
        Ok(Value::Unit.into())
    })?;
    // Stop replay immediately after the head commit, before its private steps.
    checkpoint(&store, 3)?;
    let branch_ingress = fresh(&mut store, OWNER, 10, 99).ingress();
    let bound = commonfabric_core_store::events::reserved_bound(&store)?;
    assert!(bound > branch_ingress);
    let mut private = Branch::open(&store, OWNER, 100).unwrap();
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    let mut row = store.read(|s| s.get(key, &[33; 32]))?.unwrap();
    row.fields.insert(1, Value::Int(85));
    overlay.upserts.push((key, row));
    overlay.outbox.push(OutboxEntry {
        idempotency_key: [32; 32],
        sink: b"private".to_vec(),
        payload: b"branch".to_vec(),
        label: class,
        principal: OWNER.0,
        expires_at_ms: 500,
    });
    private
        .record(
            &mut store,
            commonfabric_core_store::sequencer::QueuedEvent {
                ingress: branch_ingress,
                principal: OWNER.0,
                target: target(10).encode(),
                retry_key: None,
                plan_hash: hash.0,
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 100,
                random_seed: [0; 32],
            },
            overlay,
        )
        .unwrap();
    assert_eq!(checkpoint(&store, 3)?.events_processed, 0);
    assert_eq!(checkpoint(&store, 3)?.events_processed, 0);
    let probe = dir.path().join("reservation.sqlite");
    fs::copy(&copy, &probe).unwrap();
    let mut reopened = Store::open(&probe)?;
    assert_eq!(
        Branch::open(&reopened, OWNER, 100).unwrap().events(),
        private.events()
    );
    assert!(fresh(&mut reopened, OWNER, 10, 100).ingress() > bound);
    let digest = invitations::digest(SPACE, INV, SECRET);
    let mut call = event(&invite);
    call.review = Some(evidence);
    call.arguments_digest = digest;
    submit(&mut store, &call, |tx| {
        let review = Review {
            role: Role::Writer,
            addressee: None,
            max_uses: 2,
            expires_at_ms: 200,
            shows_member_access: true,
            space_name: None,
            inviter_name: None,
        };
        tx.invite(
            Issue {
                issuer: OWNER,
                acts_for: false,
                id: INV,
                role: review.role,
                addressee: None,
                max_uses: 2,
                expires_at_ms: 200,
                note: "Join us".into(),
                space_name: None,
                inviter_name: None,
                reviewed: Some(review),
            },
            Some(digest),
            Settings {
                invitation_by_secret: true,
                max_lifetime_ms: 200,
            },
        )?;
        project(tx, 3, INV.to_vec())?;
        Ok(Value::Unit.into())
    })?;
    checkpoint(&store, 4)?;
    let join = fresh(&mut store, USER, 8, 5);
    submit(&mut store, &event(&join), |tx| {
        tx.redeem(INV, PresentedDigest::new(SPACE, INV, SECRET))?;
        project(tx, 5, INV.to_vec())?;
        Ok(Value::Unit.into())
    })?;
    checkpoint(&store, 5)?;
    let signed = statement(
        &publisher,
        1,
        None,
        Action::Release {
            plan: hash.0,
            subplans: vec![],
            lock: content_hash(&files.lock),
            bundle: Some(record.bundle_hash),
            revision: 1,
            base: 0,
            issued_at_ms: 5,
        },
    );
    publish(
        &mut store,
        6,
        &publisher,
        true,
        &signed,
        Material::Release {
            running: &[hash],
            lock: &files.lock,
        },
    )?;

    let server = SigningKey::from_seed(&[91; 32]);
    let mut next = executable.clone();
    next.header.execution_profile = ProfileHash([2; 32]);
    let mut migration = commonfabric_core_store::binding::ReleaseMigration::begin(
        &mut store,
        &next,
        [(key.relation, [key.relation].into())].into(),
    )?;
    checkpoint(&store, 6)?;
    let mut labels = LabelStore::open(&store).unwrap();
    let other = labels
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(server.did().to_string())]],
                ..Default::default()
            })
        })
        .unwrap();
    let joined = labels
        .class_shape(class)
        .unwrap()
        .join(labels.class_shape(other).unwrap());
    let joined_id = labels.next_class(0).unwrap();
    assert_eq!(joined.confidentiality().len(), 2);
    assert!(
        !migration.turn_with_labels(&mut store, 1, |_, mut inputs, _, additions| {
            let mut row = inputs.remove(&key.relation).unwrap();
            additions.push((joined_id, joined.clone()));
            row.field_labels.insert(1, joined_id);
            row.fields.insert(1, Value::Int(84));
            Ok(row)
        })?
    );
    checkpoint(&store, 6)?;
    {
        let partial = Store::open(&copy)?;
        assert_eq!(
            LabelStore::open(&partial).unwrap().class_shape(joined_id),
            Some(&joined)
        );
    }
    let follow_id = follow(&mut store);
    // A writer between pages allocates the only new class. The page
    // reuses it without interning anything in the migration transaction.
    let mut labels = LabelStore::open(&store).unwrap();
    let interleaved = labels
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(
                    SigningKey::from_seed(&[92; 32]).did().to_string(),
                )]],
                ..Default::default()
            })
        })
        .unwrap();
    assert!(interleaved > joined_id);
    assert!(migration.turn(&mut store, 2, |_, mut inputs, _| {
        let mut row = inputs.remove(&key.relation).unwrap();
        assert_eq!(row.id, [34; 32]);
        row.field_labels.insert(1, interleaved);
        row.fields.insert(1, Value::Int(86));
        Ok(row)
    })?);
    checkpoint(&store, 7)?;
    assert_eq!(
        LabelStore::open(&Store::open(&copy)?)
            .unwrap()
            .class_shape(interleaved),
        labels.class_shape(interleaved)
    );
    let cutover = fresh(&mut store, OWNER, 11, 7);
    submit(&mut store, &event(&cutover), |tx| {
        let Statement::Upgrade(mut record) = upgrade(&server, follow_id, 1).statement else {
            unreachable!()
        };
        record.prior_plan = hash.0;
        record.new_plan = executable_hash(&next)?.0;
        record.position = tx.positions.space_position;
        let signed = Statement::Upgrade(record).sign(&server).unwrap();
        tx.writer
            .advance_follow_installed(server.did(), &signed, observation(None))?;
        tx.install_release(
            &next,
            commonfabric_core_store::space::follow::ReleaseInstall {
                number: 1,
                prior: hash.0,
                digest: signed.digest().unwrap(),
                restored_position: None,
                migration: Some(&migration),
                evidence: None,
            },
        )?;
        Ok(Value::Unit.into())
    })?;
    checkpoint(&store, 8)?;
    let dest = Store::open(&copy)?;
    let replayed = Branch::open(&dest, OWNER, 100).unwrap();
    assert_eq!(replayed.events(), private.events());
    assert_eq!(replayed.effects(), private.effects());
    assert_eq!(replayed.effects().len(), 1);
    assert_eq!(
        dest.read(|s| s.get(key, &[33; 32]))?.unwrap().fields[&1],
        Value::Int(84)
    );
    assert_eq!(
        dest.read(|s| s.get(key, &[34; 32]))?.unwrap().fields[&1],
        Value::Int(86)
    );
    assert_eq!(dest.read(|s| s.instance_label(id))?, Some(class));
    assert_eq!(dest.installation(key.lineage)?, Some(b"installed".to_vec()));
    assert_eq!(dest.read(|s| s.root_instance())?.unwrap().id, id);
    assert_eq!(dest.list_publications()?.len(), 1);
    assert_eq!(invitations::redemptions(&dest, OWNER).unwrap().len(), 1);
    Ok(())
}

fn equivalent(source: &Path, copy: &Path) -> Result<()> {
    let db = Connection::open(source)?;
    db.execute("ATTACH DATABASE ? AS replay", [copy.to_str().unwrap()])?;
    let tables = |schema: &str| -> rusqlite::Result<Vec<String>> {
        db.prepare(&format!(
            "SELECT name FROM {schema}.sqlite_schema WHERE type='table' ORDER BY name"
        ))?
        .query_map([], |r| r.get(0))?
        .collect()
    };
    let names = tables("main")?;
    assert_eq!(names, tables("replay")?);
    for name in names {
        let table = format!("\"{}\"", name.replace('"', "\"\""));
        let columns = |schema: &str| -> rusqlite::Result<Vec<String>> {
            Ok(db
                .prepare(&format!("SELECT * FROM {schema}.{table}"))?
                .column_names()
                .into_iter()
                .map(str::to_owned)
                .collect())
        };
        let names = columns("main")?;
        assert_eq!(names, columns("replay")?, "{table}");
        let columns = names.len();
        let order = (1..=columns)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let rows = |schema: &str| -> rusqlite::Result<Vec<Vec<rusqlite::types::Value>>> {
            db.prepare(&format!("SELECT * FROM {schema}.{table} ORDER BY {order}"))?
                .query_map([], |r| (0..columns).map(|i| r.get(i)).collect())?
                .collect()
        };
        assert_eq!(rows("main")?, rows("replay")?, "{table}");
    }
    Ok(())
}
