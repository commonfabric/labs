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
                w.record_upgrade_record(key.did(), &audit, observation(None))?;
                w.install_root_candidate(candidate)?;
                Err::<(), _>(Error::Format("Abort after cutover"))
            })
            .is_err()
    );
    assert!(lookup(&store).is_none());
    assert!(store.list_upgrade_records(id).unwrap().is_empty());
    assert_eq!(store.list_follows().unwrap()[0].installed_number, 0);
    store
        .write(|w| {
            w.install_root_candidate(candidate)?;
            w.record_upgrade_record(key.did(), &audit, observation(None))
        })
        .unwrap();
    assert_eq!(lookup(&store), Some(candidate));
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

#[test]
fn automatic_refusal_is_local_to_one_follow_and_release_across_restart() {
    use commonfabric_core_store::space::follow::Refusal;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let id = follow(&mut store);
    store
        .refuse_release(
            id,
            [4; 32],
            Refusal {
                reason: "guard".into(),
                changes: Some(vec![1]),
                difference: Some(vec![2]),
            },
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.release_refusal(id, [5; 32]).unwrap().is_none());
    assert!(store.release_refusal([3; 32], [4; 32]).unwrap().is_none());
    let r = store.release_refusal(id, [4; 32]).unwrap().unwrap();
    assert_eq!(r.reason, "guard");
    assert_eq!(r.changes, Some(vec![1]));
    assert_eq!(r.difference, Some(vec![2]));
    assert!(store.list_upgrade_records(id).unwrap().is_empty());
}
