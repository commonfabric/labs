//! Exercises the native adapter and actual space transactions together.

use super::*;
use commonfabric_core_exec::{
    space_instance::{
        AdminError, Call, CompiledSave, Genesis, SaveCondition, SaveRequest, SaveResult, Session,
        SpaceInstance,
        following::{self, Event, Selection, Verb},
    },
    submit_publication,
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan},
    schema::outcome::{Disposition, Outcome, ReasonClass},
    space::Provenance,
};

fn create(name: &str, actor: PrincipalId) -> SpaceInstance {
    SpaceInstance::create(
        Store::open(name).unwrap(),
        Genesis {
            space_id: SOURCE,
            first_owner: actor,
            root_lineage: None,
            created_at_ms: 1,
        },
        false,
    )
    .unwrap()
}

fn event(actor: PrincipalId, key: &[u8]) -> Event<'_> {
    Event {
        session: Session {
            principal: actor,
            session_signing_key: actor.0,
            acts_for: false,
        },
        key,
        now_ms: 100,
        permitted: true,
    }
}

fn committed(outcome: &Outcome) {
    assert!(
        matches!(outcome.disposition, Disposition::Committed { .. }),
        "{outcome:?}"
    );
}

fn refused(outcome: Outcome, class: ReasonClass) {
    assert!(
        matches!(&outcome.disposition, Disposition::Refused{reason} if reason.class()==class),
        "{outcome:?}"
    );
}

fn save(
    s: &mut SpaceInstance,
    e: Event<'_>,
    p: &ExecutablePlan,
    check: bool,
) -> Result<SaveResult, AdminError> {
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), b"source".to_vec())].into(),
        lock: b"lock".to_vec(),
    };
    let plans = [SourcePlan {
        plan: p,
        entry: &files.entry,
        export: "default",
        debug: None,
    }];
    let lock = fixture_lock(p.header.lineage);
    let previous_lock = s
        .lineages(e.session.principal)?
        .into_iter()
        .find(|l| l.lineage == p.header.lineage)
        .map(|l| (l.bundle_id, &lock));
    s.save(
        e.session,
        SaveRequest {
            client_event_id: e.key,
            expected_plan_hash: None,
            condition: SaveCondition::None,
            check,
            branch: None,
            now_ms: e.now_ms,
        },
        || {
            Ok(CompiledSave {
                plans: &plans,
                files: &files,
                compiler_version: "test",
                lock: &lock,
                previous_lock,
                recompiled: None,
                created: Default::default(),
                consumers: &[],
                diagnostics: vec![],
            })
        },
    )
}

#[test]
fn publishing_binds_the_owner_running_compile_history_and_audience() {
    let key = SigningKey::from_seed(&[41; 32]);
    let actor = PrincipalId(key.did().digest());
    let p = plan(1, 1);
    let lineage = p.header.lineage;
    let mut s = create("publishing", actor);
    save(&mut s, event(actor, &[1; 16]), &p, false).unwrap();
    assert!(s.publications(actor).unwrap().is_empty());
    let candidate = s.release_candidate(actor, lineage).unwrap();
    assert_eq!(candidate.lock, content_hash(b"lock"));
    assert!(!candidate.difference.added.0.is_empty());
    let mut action = release(&verify_plan(&p).unwrap());
    let first = statement(&key, 1, 1, None, action.clone());
    let publish = |s: &mut SpaceInstance, e, proof: &SignedStatement| {
        submit_publication!(
            s,
            e,
            Verb::Publish,
            &proof.encode().unwrap(),
            Some(Audience::Members),
            None
        )
        .unwrap()
    };
    let mut agent = event(actor, &[2; 16]);
    agent.session.acts_for = true;
    refused(publish(&mut s, agent, &first), ReasonClass::SCOPE);
    let mut corrupt = first.clone();
    corrupt.signature[0] ^= 1;
    refused(
        publish(&mut s, event(actor, &[3; 16]), &corrupt),
        ReasonClass::Guard,
    );
    if let Action::Release { plan, .. } = &mut action {
        *plan = [0; 32];
    }
    refused(
        publish(
            &mut s,
            event(actor, &[4; 16]),
            &statement(&key, 1, 1, None, action),
        ),
        ReasonClass::Guard,
    );
    let good = event(actor, &[5; 16]);
    let receipt = publish(&mut s, good, &first);
    committed(&receipt);
    assert_eq!(receipt, publish(&mut s, good, &first));
    refused(
        publish(&mut s, event(actor, &[6; 16]), &first),
        ReasonClass::Guard,
    );
    assert!(matches!(
        s.forget(good.session, lineage, 100),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
    for l in [lineage, LineageId([0; 32])] {
        assert!(matches!(
            s.releases(SECOND, l),
            Err(AdminError::Refused(ReasonClass::NotFound))
        ));
    }
    let mut store = s.into_store().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Reader))
        .unwrap();
    drop(store);
    let mut s = SpaceInstance::open(Store::open("publishing").unwrap(), false).unwrap();
    assert_eq!(receipt, publish(&mut s, good, &first));
    let history = s.history(actor).unwrap();
    for _ in 0..100 {
        assert_eq!(s.releases(SECOND, lineage).unwrap().len(), 1);
    }
    assert_eq!(s.history(actor).unwrap(), history);
    assert!(s.publications(SECOND).is_err());
    let retract = statement(
        &key,
        1,
        1,
        Some(&first),
        Action::Retract {
            target: 1,
            reason: "bad".into(),
            issued_at_ms: 0,
        },
    );
    committed(
        &submit_publication!(
            s,
            event(actor, &[7; 16]),
            Verb::Retract,
            &retract.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
    );
    let duplicate = statement(
        &key,
        1,
        1,
        Some(&retract),
        Action::Retract {
            target: 1,
            reason: "again".into(),
            issued_at_ms: 0,
        },
    );
    refused(
        submit_publication!(
            s,
            event(actor, &[14; 16]),
            Verb::Retract,
            &duplicate.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let next = plan(2, 3);
    let target = Target {
        publisher: actor,
        source_space: SOURCE,
        lineage: [2; 32],
    };
    let deprecation = |to| {
        statement(
            &key,
            1,
            1,
            Some(&retract),
            Action::Deprecate {
                note: "move".into(),
                replacement: Some(Pointer {
                    source_space: MlDsa65Did::from_digest(SOURCE),
                    lineage: [2; 32],
                    map: Some(ReplacementMap {
                        publisher: key.did().clone(),
                        number: 1,
                        sinks: vec![(1, to)],
                        verbs: vec![(2, 4)],
                    }),
                }),
            },
        )
    };
    let replacement = || following::ReplacementPlan {
        target,
        number: 1,
        plan: &next,
    };
    refused(
        submit_publication!(
            s,
            event(actor, &[8; 16]),
            Verb::Deprecate,
            &deprecation(8).encode().unwrap(),
            None,
            Some(replacement())
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let deprecated = deprecation(3);
    committed(
        &submit_publication!(
            s,
            event(actor, &[9; 16]),
            Verb::Deprecate,
            &deprecated.encode().unwrap(),
            None,
            Some(replacement())
        )
        .unwrap(),
    );
    let hand = statement(
        &key,
        1,
        1,
        Some(&deprecated),
        Action::HandOver {
            successor: MlDsa65Did::from_digest(SECOND.0),
        },
    );
    committed(
        &submit_publication!(
            s,
            event(actor, &[10; 16]),
            Verb::HandOver,
            &hand.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
    );
    let head = s.publications(actor).unwrap().pop().unwrap();
    assert_eq!(head.publication.publisher, SECOND);
    assert!(head.publication.deprecated);
    let stale = statement(&key, 1, 2, Some(&hand), release(&verify_plan(&p).unwrap()));
    refused(
        submit_publication!(
            s,
            event(actor, &[11; 16]),
            Verb::Publish,
            &stale.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let records = s.releases(SECOND, lineage).unwrap();
    assert_eq!(records.len(), 4);
    assert!(verify_publication!(&records).is_some());
}

#[test]
fn an_agent_delivers_the_publishers_signed_release() {
    let key = SigningKey::from_seed(&[2; 32]);
    let actor = PrincipalId(key.did().digest());
    let mut s = create("delegated-publication", actor);
    let p = plan(1, 1);
    save(&mut s, event(actor, &[1; 16]), &p, false).unwrap();
    let signed = statement(&key, 1, 1, None, release(&verify_plan(&p).unwrap()));
    let e = agent_for(&mut s, actor, &[2; 16]);
    let receipt = submit_publication!(
        &mut s,
        e,
        Verb::Publish,
        &signed.encode().unwrap(),
        Some(Audience::Members),
        None
    )
    .unwrap();
    committed(&receipt);
}

fn agent(s: &mut SpaceInstance, key: &'static [u8]) -> Event<'static> {
    agent_for(s, SECOND, key)
}

fn agent_for(s: &mut SpaceInstance, actor: PrincipalId, key: &'static [u8]) -> Event<'static> {
    let mut e = event(actor, key);
    e.session.acts_for = true;
    e.session.session_signing_key = [8; 32];
    s.set_call(Some(Call {
        instance: [5; 32],
        key: key.to_vec(),
        digest: content_hash(key),
        created: 100,
        provenance: Some(Provenance {
            delegate: PrincipalId([8; 32]),
            delegation_ids: vec![[7; 16]],
        }),
    }));
    e
}

#[test]
fn standing_follow_scope_replacement_installer_transfer_and_restart() {
    let p = plan(1, 1);
    let mut s = create("following", OWNER);
    let mut store = s.into_store().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    let writer = PrincipalId([7; 32]);
    store
        .set_member(Subject::Principal(writer), Some(Role::Writer))
        .unwrap();
    s = SpaceInstance::open(store, false).unwrap();
    let f = follow(&SigningKey::from_seed(&[22; 32]));
    let select = || Selection::Lineage(f.target);
    refused(
        s.follow(event(writer, &[1; 16]), select(), f.settings)
            .unwrap(),
        ReasonClass::Role(Role::Owner),
    );
    let mut denied = agent(&mut s, &[2; 16]);
    denied.permitted = false;
    refused(
        s.follow(denied, select(), f.settings).unwrap(),
        ReasonClass::SCOPE,
    );
    let e = agent(&mut s, &[3; 16]);
    let receipt = s
        .follow(
            e,
            Selection::Standing {
                existing: &[f.target],
            },
            f.settings,
        )
        .unwrap();
    committed(&receipt);
    assert_eq!(
        s.follow(
            e,
            Selection::Standing {
                existing: &[f.target]
            },
            f.settings
        )
        .unwrap(),
        receipt
    );
    let narrow = Event {
        permitted: false,
        ..e
    };
    assert_eq!(
        s.follow(narrow, select(), f.settings).unwrap().disposition,
        Disposition::Undisclosed
    );
    let rows = s.follows(OWNER).unwrap();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.origin.delegate, Some(PrincipalId([8; 32])));
        assert_eq!(row.origin.owner, SECOND);
        assert_eq!(row.fields().len(), following::VIEWS[2].2.len());
    }
    assert!(s.follows(writer).is_err());
    s.set_call(None);
    committed(
        &s.follow(event(OWNER, &[4; 16]), select(), f.settings)
            .unwrap(),
    );
    let old = s.follows(OWNER).unwrap()[1].lineage.unwrap();
    assert_eq!(old.origin.owner, OWNER);
    assert!(matches!(
        save(&mut s, event(OWNER, &[5; 16]), &p, false),
        Err(AdminError::Refused(ReasonClass::Guard))
    ));
    assert!(matches!(
        save(&mut s, event(OWNER, &[6; 16]), &p, true),
        Ok(SaveResult::Checked(_))
    ));
    let e = agent(&mut s, &[7; 16]);
    committed(&s.unfollow(e, Some(p.header.lineage)).unwrap());
    let log = s.store().follow_history().unwrap();
    drop(s);
    let mut s = SpaceInstance::open(Store::open("following").unwrap(), false).unwrap();
    assert_eq!(log, s.store().follow_history().unwrap());
    assert_eq!(
        s.rule_installer(Installer::Follow(old.follow_id)).unwrap(),
        Installer::Principal(SECOND)
    );
    let active: Vec<_> = s
        .follows(OWNER)
        .unwrap()
        .into_iter()
        .filter(|r| r.active)
        .collect();
    assert_eq!(active.len(), 1);
    assert!(active[0].lineage.is_none());
    committed(&s.unfollow(event(OWNER, &[8; 16]), None).unwrap());
    save(&mut s, event(OWNER, &[9; 16]), &p, false).unwrap();
}

#[test]
fn apply_keeps_the_configured_predecessor_on_reopen() {
    for (name, source, target) in [
        (
            "apply-configured",
            LineageId([1; 32]),
            following::Apply::Release(1),
        ),
        (
            "replace-configured",
            LineageId([2; 32]),
            following::Apply::Replacement([3; 32]),
        ),
    ] {
        let mut store = create(name, OWNER).into_store().unwrap();
        let mut candidate = plan(1, 1);
        candidate.effects.get_mut(&EffectId(1)).unwrap().sink = "updated".into();
        let lock = fixture_lock(candidate.header.lineage);
        let verified = verify_plan(&candidate).unwrap();
        store.install_plan(&candidate).unwrap();
        store.install_plan(&plan(1, 1)).unwrap();
        store.install_plan(&plan(2, 1)).unwrap();
        let mut s = SpaceInstance::open(store, false).unwrap();
        let lineage = candidate.header.lineage;
        let prior = s.running(lineage).unwrap();
        let current = s.running(source).unwrap();
        assert_ne!(prior.plan_hash, verified.hash());
        let receipt = s
            .apply(event(OWNER, &[5; 16]), source, target, |_, request| {
                assert_eq!(request.current, Some(current));
                Ok(following::Applied {
                    plan: &verified,
                    bundle: None,
                    locks: Some(LockUpgradeInput {
                        current: &lock,
                        candidate: &lock,
                    }),
                })
            })
            .unwrap();
        committed(&receipt);
        let saved = s.running(lineage).unwrap();
        assert_eq!(saved.revision, prior.revision + 1);
        drop(s);
        let s = SpaceInstance::open(Store::open(name).unwrap(), false).unwrap();
        assert_eq!(s.running(lineage), Some(saved));
        assert_eq!(s.installations(OWNER).unwrap(), [(prior.plan_hash, saved)]);
        assert!(
            s.store()
                .admin_changes(0)
                .unwrap()
                .into_iter()
                .any(|(batch, _, change)| {
                    batch == saved.position
                        && matches!(
                            change,
                            commonfabric_core_store::space::AdminChange::Install {
                                writer_changes: Some(_),
                                ..
                            }
                        )
                })
        );
    }
}

#[test]
fn apply_rolls_back_refused_work_and_uses_the_owners_fresh_event() {
    let s = create("apply", OWNER);
    let mut store = s.into_store().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    let mut s = SpaceInstance::open(store, false).unwrap();
    let p = plan(1, 1);
    let verified = verify_plan(&p).unwrap();
    save(&mut s, event(OWNER, &[10; 16]), &p, false).unwrap();
    s.forget(event(OWNER, &[11; 16]).session, p.header.lineage, 100)
        .unwrap();
    let f = follow(&SigningKey::from_seed(&[23; 32]));
    let l = LineageId(f.target.lineage);
    let target = following::Apply::Release(1);
    committed(
        &s.follow(
            event(OWNER, &[1; 16]),
            Selection::Lineage(f.target),
            Settings {
                mode: Mode::Review,
                ..f.settings
            },
        )
        .unwrap(),
    );
    let log = s.store().follow_history().unwrap();
    let e = agent(&mut s, &[2; 16]);
    refused(
        s.apply(e, l, target, |tx, request| {
            assert_eq!(request.actor, SECOND);
            tx.writer
                .mark_replacement_applied(request.follow.unwrap().follow_id)?;
            Err(following::Failure::Refused(ReasonClass::Guard))
        })
        .unwrap(),
        ReasonClass::Guard,
    );
    assert_eq!(s.store().follow_history().unwrap(), log);
    let e = agent(&mut s, &[3; 16]);
    let server = SigningKey::from_seed(&[11; 32]);
    let receipt = s
        .apply(e, l, target, |tx, request| {
            let follow = request.follow.unwrap();
            assert_eq!(request.actor, SECOND);
            let record = Statement::Upgrade(commonfabric_core_identity::releases::UpgradeRecord {
                server: server.did().clone(),
                space: MlDsa65Did::from_digest(SOURCE),
                lineage: l.0,
                number: 1,
                follow_id: follow.follow_id,
                owner: MlDsa65Did::from_digest(OWNER.0),
                publisher: MlDsa65Did::from_digest(f.target.publisher.0),
                release_digest: [4; 32],
                prior_plan: [0; 32],
                new_plan: verified.hash().0,
                reach: Reach::default().encode(),
                difference: Difference::default().encode(),
                position: tx.positions.space_position,
            })
            .sign(&server)
            .unwrap();
            tx.writer.advance_follow_installed(
                server.did(),
                &record,
                Observation {
                    target: f.target,
                    installed_digest: None,
                },
            )?;
            Ok(following::Applied {
                plan: &verified,
                bundle: None,
                locks: None,
            })
        })
        .unwrap();
    committed(&receipt);
    let live = s.lineages(OWNER).unwrap();
    assert_eq!(live[0].plan_hash, verified.hash());
    drop(s);
    let mut s = SpaceInstance::open(Store::open("apply").unwrap(), false).unwrap();
    let e = agent(&mut s, &[3; 16]);
    assert_eq!(s.lineages(OWNER).unwrap(), live);
    assert_eq!(
        receipt,
        s.apply(e, l, target, |_, _| unreachable!()).unwrap()
    );
    let row = s.follows(OWNER).unwrap().pop().unwrap();
    assert_eq!(row.lineage.unwrap().installed_number, 1);
    assert_eq!(row.upgrades.len(), 1);
    let state = |publisher, digest| {
        s.follows_with(OWNER, |_| {
            Some(following::Stage {
                publisher,
                observed_digest: digest,
                state: following::State::Staged,
                number: Some(2),
                changes: None,
                difference: Some(vec![4]),
                deprecation: None,
                refusal: None,
            })
        })
        .unwrap()[0]
            .state
    };
    assert_eq!(state(SECOND, None), following::State::Suspended);
    assert_eq!(state(f.target.publisher, None), following::State::Conflict);
    assert_eq!(
        state(f.target.publisher, Some([4; 32])),
        following::State::Staged
    );
}

#[test]
fn public_release_history_survives_source_edits_and_checks_previous_and_revision() {
    let key = SigningKey::from_seed(&[44; 32]);
    let owner = PrincipalId(key.did().digest());
    let mut s = create("public", owner);
    let p = plan(1, 1);
    let lineage = p.header.lineage;
    let verified = verify_plan(&p).unwrap();
    save(&mut s, event(owner, &[1; 16]), &p, false).unwrap();
    let mut first_action = release(&verified);
    if let Action::Release { bundle, .. } = &mut first_action {
        *bundle = s.release_candidate(owner, lineage).unwrap().saved.bundle_id;
    }
    let other = SigningKey::from_seed(&[45; 32]);
    let wrong = statement(&other, 1, 1, None, first_action.clone());
    let first = statement(&key, 1, 1, None, first_action);
    let bytes = first.encode().unwrap();
    refused(
        submit_publication!(
            s,
            event(owner, &[2; 16]),
            Verb::Publish,
            &wrong.encode().unwrap(),
            Some(Audience::Everyone),
            None
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let mut delivery = event(owner, &[3; 16]);
    delivery.session.session_signing_key = [1; 32];
    committed(
        &submit_publication!(
            s,
            delivery,
            Verb::Publish,
            &bytes,
            Some(Audience::Everyone),
            None
        )
        .unwrap(),
    );
    save(&mut s, event(owner, &[4; 16]), &p, false).unwrap();
    let stale = statement(&key, 1, 2, Some(&first), release(&verified));
    refused(
        submit_publication!(
            s,
            event(owner, &[5; 16]),
            Verb::Publish,
            &stale.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let mut action = release(&verified);
    if let Action::Release { revision, .. } = &mut action {
        *revision = 2;
    }
    let broken = statement(&key, 1, 2, None, action.clone());
    refused(
        submit_publication!(
            s,
            event(owner, &[6; 16]),
            Verb::Publish,
            &broken.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
        ReasonClass::Guard,
    );
    let second = statement(&key, 1, 2, Some(&first), action);
    committed(
        &submit_publication!(
            s,
            event(owner, &[7; 16]),
            Verb::Publish,
            &second.encode().unwrap(),
            None,
            None
        )
        .unwrap(),
    );
    let public = s.releases(SECOND, lineage).unwrap();
    assert_eq!(public.len(), 2);
    assert_eq!(public[0].bytes, bytes);
    assert!(verify_publication!(&public).is_some());
    assert_eq!(s.publications(owner).unwrap()[0].publication.number, 2);
}
