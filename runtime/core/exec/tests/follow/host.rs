//! T-LABEL-34, T-IDENT-15 and the native FOLLOW-8 and FOLLOW-29 boundaries.

#![forbid(unsafe_code)]

mod space_instance;

use std::collections::BTreeMap;

use commonfabric_core_exec::{
    follow_upgrade_statement,
    upgrade::{UpgradeEngine, UpgradeEvent, UpgradeSpace, follow::*, succession::AdmittedBy},
    verified_follow_record, verify_publication,
};
use commonfabric_core_identity::{
    MlDsa65Did, SigningKey,
    releases::{
        Action, PublicationStatement, Replacement as Pointer, ReplacementMap, SignedStatement,
        Statement, verify_statement,
    },
};
use commonfabric_core_ir::{bundle::content_hash, plan::*};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    instances::Instance,
    members::{Role, Subject},
    space::follow::*,
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, VerifiedPlan,
    upgrade::{LockScope, LockSnapshot, LockUpgradeInput, UpgradeCheckInput},
    verify_plan,
};

const SPACE: [u8; 32] = [11; 32];
const OWNER: PrincipalId = PrincipalId([12; 32]);
const SECOND: PrincipalId = PrincipalId([13; 32]);
const SOURCE: [u8; 32] = [14; 32];
const NOW: Occasion = Occasion {
    space: SPACE,
    staged_revision: 22,
    current_revision: 22,
    now_ms: 110,
};
const ROW: TypeId = TypeId(1);
const UNIT: TypeId = TypeId(0);

fn plan(lineage: u8, id: u32) -> ExecutablePlan {
    let function = |signature, kind, parameters| Function {
        signature,
        kind,
        locals: vec![],
        effects: Default::default(),
        calls: Default::default(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters,
            result: None,
            instructions: vec![],
            exit: Exit::Return { value: None },
        },
    };
    let mut p = ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([lineage; 32]),
        },
        types: vec![
            TypeDef::Unit,
            TypeDef::Row {
                fields: Default::default(),
            },
            TypeDef::Signature {
                parameters: vec![ROW],
                result: UNIT,
            },
            TypeDef::Signature {
                parameters: vec![],
                result: UNIT,
            },
        ],
        functions: vec![
            function(TypeId(2), FunctionKind::Handler, vec![ROW]),
            function(TypeId(3), FunctionKind::Pure, vec![]),
        ],
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    };
    for n in [id, id + 1] {
        let handler = HandlerId(n + 10);
        p.handlers.insert(
            handler,
            HandlerDef {
                function: FunctionId(0),
                argument_row_type: ROW,
                result: UNIT,
                state: Default::default(),
                exported_verb: Some(VerbId(n)),
                bound: false,
                effects: Default::default(),
            },
        );
        p.interface.verbs.insert(
            VerbId(n),
            ExportVerb {
                name: ExportName {
                    current: if n == id { "send" } else { "other" }.into(),
                    former: Default::default(),
                },
                handler,
                argument_row_type: ROW,
                result: UNIT,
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
        p.effects.insert(
            EffectId(n),
            EffectDef {
                sink: if n == id { "sink" } else { "another" }.into(),
                request: FunctionId(1),
                response: ROW,
                repeatable: false,
                receiver: handler,
                request_label: LabelExpr::Dynamic,
            },
        );
    }
    p
}

fn fixture_lock(lineage: LineageId) -> LockSnapshot<'static> {
    LockSnapshot::new(
        lineage,
        [
            (1, LockScope::Export, Some("send")),
            (2, LockScope::Export, Some("other")),
            (11, LockScope::Handler, Some("a")),
            (12, LockScope::Handler, Some("b")),
            (5, LockScope::Relation, Some("trigger")),
        ],
        BTreeMap::new(),
    )
    .unwrap()
}

fn follow(key: &SigningKey) -> Follow {
    Follow {
        follow_id: [7; 32],
        target: Target {
            source_space: SOURCE,
            lineage: [1; 32],
            publisher: PrincipalId(key.did().digest()),
        },
        origin: Origin {
            owner: OWNER,
            delegate: None,
            position: 1,
            recorded_at_ms: 1,
        },
        settings: Settings {
            mode: Mode::Auto,
            hold_ms: 10,
            keeps_source: false,
        },
        installed_number: 0,
        installed_digest: None,
        status: Status::Active,
        replacement_applied: false,
    }
}

fn statement(
    key: &SigningKey,
    lineage: u8,
    number: u64,
    prior: Option<&SignedStatement>,
    action: Action,
) -> SignedStatement {
    Statement::Publication(PublicationStatement {
        publisher: key.did().clone(),
        source_space: MlDsa65Did::from_digest(SOURCE),
        lineage: [lineage; 32],
        number,
        previous: prior.map(|p| p.digest().unwrap()),
        chain: vec![],
        action,
    })
    .sign(key)
    .unwrap()
}

fn release(plan: &VerifiedPlan<'_>) -> Action {
    Action::Release {
        plan: plan.hash().0,
        subplans: vec![],
        lock: content_hash(b"lock"),
        bundle: None,
        revision: 1,
        base: 0,
        issued_at_ms: 0,
    }
}

fn publication(
    items: &[&SignedStatement],
) -> Option<commonfabric_core_exec::upgrade::follow::Publication> {
    let records: Vec<_> = items
        .iter()
        .map(|s| RecordedStatement {
            recorded_at_ms: 100,
            bytes: s.encode().unwrap(),
        })
        .collect();
    verify_publication!(&records)
}

fn material<'a>(
    plan: &'a VerifiedPlan<'a>,
) -> commonfabric_core_exec::upgrade::follow::Material<'a> {
    commonfabric_core_exec::upgrade::follow::Material {
        plan,
        subplans: &[],
        lock: b"lock",
        bundle: None,
    }
}

#[test]
fn t_follow_4_and_8_reject_stale_conflicting_retracted_and_tampered_events() {
    let key = SigningKey::from_seed(&[1; 32]);
    let p = plan(1, 1);
    let plan = verify_plan(&p).unwrap();
    let first = statement(&key, 1, 1, None, release(&plan));
    let next = statement(&key, 1, 2, Some(&first), release(&plan));
    let mut broken = next.clone();
    broken.signature[0] ^= 1;
    assert!(publication(&[&first, &broken]).is_none());
    assert!(publication(&[&next]).is_none());
    let verified = publication(&[&first, &next]).unwrap();
    let mut f = follow(&key);
    f.installed_number = 1;
    f.installed_digest = Some(first.digest().unwrap());
    let allowed = |f, at| verified.admit(f, at, Some(&plan), material(&plan));
    assert_eq!(allowed(f, NOW).unwrap().number(), 2);
    assert!(allowed(f, Occasion { now_ms: 109, ..NOW }).is_none());
    assert!(
        allowed(
            f,
            Occasion {
                current_revision: 23,
                ..NOW
            }
        )
        .is_none()
    );
    for invalid in [
        Follow {
            status: Status::Unfollowed,
            ..f
        },
        Follow {
            installed_digest: None,
            ..f
        },
        Follow {
            installed_digest: Some([0; 32]),
            ..f
        },
        Follow {
            installed_number: 2,
            installed_digest: Some(next.digest().unwrap()),
            ..f
        },
        Follow {
            settings: Settings {
                mode: Mode::Review,
                ..f.settings
            },
            ..f
        },
        Follow {
            target: Target {
                source_space: SPACE,
                ..f.target
            },
            ..f
        },
    ] {
        assert!(allowed(invalid, NOW).is_none());
    }
    let mut wrong = material(&plan);
    wrong.lock = b"other";
    assert!(verified.admit(f, NOW, None, wrong).is_none());
    let retract = statement(
        &key,
        1,
        2,
        Some(&next),
        Action::Retract {
            target: 2,
            reason: "withdrawn".into(),
            issued_at_ms: 0,
        },
    );
    assert!(
        publication(&[&first, &next, &retract])
            .unwrap()
            .admit(f, NOW, None, material(&plan))
            .is_none()
    );
}

#[test]
fn hand_over_verifies_history_but_requires_the_successor_to_be_named() {
    let a = SigningKey::from_seed(&[1; 32]);
    let b = SigningKey::from_seed(&[2; 32]);
    let p = plan(1, 1);
    let plan = verify_plan(&p).unwrap();
    let first = statement(&a, 1, 1, None, release(&plan));
    let hand = statement(
        &a,
        1,
        1,
        Some(&first),
        Action::HandOver {
            successor: b.did().clone(),
        },
    );
    let next = statement(&b, 1, 2, Some(&hand), release(&plan));
    assert!(publication(&[&first, &next]).is_none());
    let history = publication(&[&first, &hand, &next]).unwrap();
    assert!(
        history
            .admit(follow(&a), NOW, None, material(&plan))
            .is_none()
    );
    assert!(
        history
            .admit(follow(&b), NOW, None, material(&plan))
            .is_some()
    );
}

#[test]
fn t_label_34_and_ident_15_follow_after_leave_and_owner_history() {
    let publisher = SigningKey::from_seed(&[2; 32]);
    let server = SigningKey::from_seed(&[3; 32]);
    let mut base = plan(1, 1);
    base.types.push(TypeDef::Bool);
    let a = plan(1, 1);
    let mut b = a.clone();
    b.interface.sender_handlers.insert(HandlerId(11));
    let base = verify_plan(&base).unwrap();
    let old = verify_plan(&a).unwrap();
    let next = verify_plan(&b).unwrap();
    let first = statement(&publisher, 1, 1, None, release(&old));
    let second = statement(&publisher, 1, 2, Some(&first), release(&next));
    let publication = publication(&[&first, &second]).unwrap();
    let lineage = old.header.lineage;
    let lock = fixture_lock(lineage);
    let locks = || LockUpgradeInput {
        current: &lock,
        candidate: &lock,
    };
    let mut store = Store::open("history").unwrap();
    store.prepare_instances().unwrap();
    store.install_plan(&base).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let id = store.configured_instance(lineage).unwrap();
    store
        .write(|w| {
            w.create_instance(
                Instance {
                    id,
                    lineage,
                    plan: base.hash(),
                    owner: None,
                },
                &Default::default(),
            )
        })
        .unwrap();
    let event = |ingress| UpgradeEvent {
        actor: OWNER,
        ingress,
        now_ms: 110,
        source: None,
    };
    {
        let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
        let mut engine = UpgradeEngine::begin(
            &mut space,
            UpgradeCheckInput::new(&base, &old, locks()),
            event(1),
            Default::default(),
        )
        .unwrap();
        while !engine.ready() {
            engine.wait_for_batch().unwrap();
            engine.turn().unwrap();
        }
        engine.cutover().unwrap();
    }
    let f = follow(&publisher);
    store
        .write(|w| w.record_follow(f.origin, f.target, f.settings))
        .unwrap();
    let f = store.list_follows().unwrap()[0];
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    for role in [Some(Role::Reader), None] {
        store.set_member(Subject::Principal(OWNER), role).unwrap();
        assert_eq!(
            publication
                .admit(f, NOW, Some(&old), material(&next))
                .unwrap()
                .actor(),
            OWNER
        );
    }
    let proof = publication
        .admit(f, NOW, Some(&old), material(&next))
        .unwrap();
    let statement = follow_upgrade_statement!(&proof, server.did(), 2);
    let signed = statement.clone().sign(&server).unwrap();
    let attested = verified_follow_record!(&proof, &signed, server.did(), 2).unwrap();
    assert!(verified_follow_record!(&proof, &signed, server.did(), 3).is_none());
    let Statement::Upgrade(mut wrong) = statement else {
        unreachable!()
    };
    wrong.owner = publisher.did().clone();
    let misattributed = Statement::Upgrade(wrong).sign(&server).unwrap();
    assert!(verified_follow_record!(&proof, &misattributed, server.did(), 2).is_none());
    verify_statement(&signed, None, server.did(), 0).unwrap();
    assert!(verify_statement(&signed, None, publisher.did(), 0).is_err());
    let Statement::Upgrade(u) = &signed.statement else {
        panic!()
    };
    assert_eq!(u.owner.digest(), OWNER.0);
    assert_eq!(
        u.difference,
        reach(&a).unwrap().difference(&reach(&b).unwrap()).encode()
    );
    assert_eq!(u.reach, reach(&b).unwrap().encode());
    assert!(
        proof
            .difference()
            .added
            .0
            .contains_key(&Capability::Sender(HandlerId(11)))
    );
    let record = signed.digest().unwrap();
    let input = || UpgradeCheckInput::new(&old, &next, locks());
    let carry = Carry::check(&input()).unwrap();
    assert!(!carry.accepts_gesture(old.hash()));
    assert!(carry.accepts_gesture(next.hash()));
    assert!(carry.admits(lineage, VerbScope::Name(&"send".into()), VerbId(1)));
    assert!(!carry.admits(lineage, VerbScope::Id(VerbId(1)), VerbId(2)));
    assert!(!carry.admits(LineageId([2; 32]), VerbScope::All, VerbId(2)));
    assert_eq!(
        carry.bindings(&BTreeMap::from([(EffectId(1), 1), (EffectId(6), 2)])),
        BTreeMap::from([(EffectId(1), 1)])
    );
    {
        let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
        assert!(UpgradeEngine::begin(&mut space, input(), event(2), Default::default()).is_err());
        assert!(
            UpgradeEngine::begin_follow(
                &mut space,
                input(),
                UpgradeEvent {
                    actor: SECOND,
                    ..event(2)
                },
                None,
                attested,
                Default::default()
            )
            .is_err()
        );
        let mut engine = UpgradeEngine::begin_follow(
            &mut space,
            input(),
            event(2),
            None,
            attested,
            Default::default(),
        )
        .unwrap();
        while !engine.ready() {
            engine.wait_for_batch().unwrap();
            engine.turn().unwrap();
        }
        engine.cutover().unwrap();
    }
    store
        .write(|w| w.advance_follow_installed(server.did(), &signed, proof.observation()))
        .unwrap();
    assert_eq!(store.list_follows().unwrap()[0].installed_number, 2);
    drop(store);
    let mut store = Store::open("history").unwrap();
    let space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
    let links = space.succession_chain().unwrap();
    assert_eq!(links[0].admitted_by, AdmittedBy::Owner(Some(OWNER)));
    assert_eq!(
        links[1].admitted_by,
        AdmittedBy::Follow {
            follow_id: f.follow_id,
            number: 2,
            release_digest: second.digest().unwrap(),
            record_digest: record
        }
    );
    assert_eq!(space.hash(), next.hash());
}

#[test]
fn view_67_rechecks_both_parties_and_transfers_only_the_withdrawn_rules() {
    let f = follow(&SigningKey::from_seed(&[1; 32]));
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    let id = RuleId(1);
    let mut installers = Installers::from([
        (id, Installer::Follow(f.follow_id)),
        (RuleId(2), Installer::Follow([9; 32])),
    ]);
    let principal = PrincipalId([15; 32]);
    assert!(may_fire(installers[&id], principal, false, &[f], |p| p == principal));
    assert!(!may_fire(installers[&id], principal, true, &[f], |_| true));
    assert!(!may_fire(installers[&id], principal, false, &[f], |_| {
        false
    }));
    assert!(!may_fire(
        installers[&id],
        principal,
        false,
        &[Follow {
            status: Status::Unfollowed,
            ..f
        }],
        |_| true
    ));
    assert!(!unfollow(
        &mut installers,
        f.follow_id,
        OWNER,
        store.members()
    ));
    assert!(unfollow(
        &mut installers,
        f.follow_id,
        SECOND,
        store.members()
    ));
    assert_eq!(installers[&RuleId(2)], Installer::Follow([9; 32]));
    assert!(may_fire(installers[&id], principal, false, &[], |p| p
        == principal
        || p == SECOND));
    assert!(!may_fire(installers[&id], principal, false, &[], |p| p == principal));
}

#[test]
fn t_follow_15_pairs_only_the_signed_sinks_and_verbs() {
    let key = SigningKey::from_seed(&[1; 32]);
    let a = plan(1, 1);
    let b = plan(2, 3);
    let old = verify_plan(&a).unwrap();
    let next = verify_plan(&b).unwrap();
    let first = statement(&key, 1, 1, None, release(&old));
    let new = statement(&key, 2, 1, None, release(&next));
    let target = publication(&[&new]).unwrap();
    let deprecate = |sink, number, prior| {
        statement(
            &key,
            1,
            number,
            Some(prior),
            Action::Deprecate {
                note: "replace".into(),
                replacement: Some(Pointer {
                    source_space: MlDsa65Did::from_digest(SOURCE),
                    lineage: [2; 32],
                    map: Some(ReplacementMap {
                        publisher: key.did().clone(),
                        number: 1,
                        sinks: vec![(1, sink)],
                        verbs: vec![(2, 4)],
                    }),
                }),
            },
        )
    };
    let deprecated = deprecate(3, 1, &first);
    let origin = publication(&[&first, &deprecated]).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    let f = follow(&key);
    store
        .write(|w| w.record_follow(f.origin, f.target, f.settings))
        .unwrap();
    let f = store.list_follows().unwrap()[0];
    // A local plan can match the release before the first installation.
    let maps = |publication: &commonfabric_core_exec::upgrade::follow::Publication, f| {
        publication
            .replacement(f, NOW, Apply::Auto, (&old, old.hash()), &target, &next)
            .is_some()
    };
    assert!(!maps(&origin, f));
    let f = Follow {
        installed_number: 1,
        installed_digest: Some(first.digest().unwrap()),
        ..f
    };
    // Two releases can have the same plan. The map names the second.
    let again = statement(&key, 1, 2, Some(&first), release(&old));
    let later = publication(&[&first, &again, &deprecate(3, 2, &again)]).unwrap();
    assert!(!maps(&later, f));
    assert!(maps(
        &later,
        Follow {
            installed_number: 2,
            installed_digest: Some(again.digest().unwrap()),
            ..f
        }
    ));
    let review = Follow {
        settings: Settings {
            mode: Mode::Review,
            ..f.settings
        },
        ..f
    };
    assert!(
        origin
            .replacement(review, NOW, Apply::Auto, (&old, old.hash()), &target, &next)
            .is_none()
    );
    assert!(
        origin
            .replacement(
                review,
                NOW,
                Apply::Owner(SECOND, store.members()),
                (&old, old.hash()),
                &target,
                &next
            )
            .is_some()
    );
    assert!(
        publication(&[&first, &deprecate(99, 1, &first)])
            .unwrap()
            .replacement(f, NOW, Apply::Auto, (&old, old.hash()), &target, &next)
            .is_none()
    );
    let map = origin
        .replacement(f, NOW, Apply::Auto, (&old, old.hash()), &target, &next)
        .unwrap();
    assert_eq!(map.actor(), OWNER);
    // The server can have compiled the source of the release again.
    let mut other = a.clone();
    other.types.push(TypeDef::Bool);
    let other = verify_plan(&other).unwrap();
    let replacement =
        |released| origin.replacement(f, NOW, Apply::Auto, (&other, released), &target, &next);
    assert!(replacement(other.hash()).is_none());
    let recompiled = replacement(old.hash()).unwrap();
    assert_eq!(recompiled.target(), map.target());
    assert!(recompiled.admits(old.header.lineage, VerbScope::Id(VerbId(2)), VerbId(4)));
    assert!(!recompiled.admits(old.header.lineage, VerbScope::Id(VerbId(1)), VerbId(4)));
    let sinks = BTreeMap::from([(EffectId(1), "bound"), (EffectId(2), "ignored")]);
    assert_eq!(
        map.bindings(&sinks).unwrap(),
        BTreeMap::from([(EffectId(3), "bound")])
    );
    assert!(map.admits(old.header.lineage, VerbScope::Id(VerbId(2)), VerbId(4)));
    assert!(!map.admits(old.header.lineage, VerbScope::Id(VerbId(1)), VerbId(4)));
    assert!(!map.admits(old.header.lineage, VerbScope::All, VerbId(3)));
    assert!(store.write(|w| map.record(w, 2, 110)).is_err());
    store.install_plan(&b).unwrap();
    store.write(|w| map.record(w, 2, 110)).unwrap();
    let records = store.list_follows().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records[0].replacement_applied);
    assert_eq!(records[0].status, Status::Active);
    assert_eq!(records[1].origin.owner, OWNER);
    assert_eq!(records[1].target, map.target());
    assert_eq!(records[1].settings, f.settings);
    assert!(store.write(|w| map.record(w, 3, 111)).is_err());
}

#[test]
fn t_follow_9_reach_records_additions_removals_and_changes_in_declaration_order() {
    let before = plan(1, 1);
    let mut after = before.clone();
    let removed = after.effects.remove(&EffectId(2)).unwrap();
    after.effects.insert(EffectId(3), removed);
    after.functions[1].effects.reads.fields.insert(FieldUse {
        relation: RelationId(1),
        field: FieldId(3),
    });
    after.interface.sender_handlers.insert(HandlerId(11));
    after.inputs.insert(
        InputId(2),
        InputDef {
            ty: ROW,
            kind: InputKind::Reference {
                reads: [FieldId(1)].into(),
                writes: [FieldId(2)].into(),
            },
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source: WishSource::Home,
                name: "home".into(),
            }),
        },
    );
    after.rules.insert(
        RuleId(1),
        RuleDef {
            query: QueryId(1),
            trigger: RuleTrigger::Change,
            handler: HandlerId(11),
            principal: RulePrincipal::InstanceOwner,
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 1000,
                effects: 1,
                interval_seconds: 2,
            },
        },
    );
    after.queries.insert(
        QueryId(1),
        QueryDef {
            parameters: vec![],
            nodes: vec![],
            output: QueryEdge {
                node: NodeId(0),
                row_type: ROW,
            },
            viewer_dependent: false,
            inputs: [ViewInput::Relation {
                relation: RelationId(1),
            }]
            .into(),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    let a = reach(&before).unwrap();
    let b = reach(&after).unwrap();
    let diff = a.difference(&b);
    assert_eq!(Reach::decode(&b.encode()).unwrap(), b);
    assert_eq!(Difference::decode(&diff.encode()).unwrap(), diff);
    assert!(Difference::decode(&diff.encode()[..diff.encode().len() - 1]).is_none());
    assert_eq!(diff.added.0.len(), 4);
    for key in [
        Capability::Sink(EffectId(3)),
        Capability::Input(InputId(2)),
        Capability::Sender(HandlerId(11)),
        Capability::Rule(RuleId(1)),
    ] {
        assert!(diff.added.0.contains_key(&key));
    }
    assert!(diff.removed.0.contains_key(&Capability::Sink(EffectId(2))));
    assert!(diff.changed.contains_key(&Capability::Sink(EffectId(1))));
    let mut reversed = after.clone();
    reversed.effects = after.effects.clone().into_iter().rev().collect();
    assert_eq!(b.encode(), reach(&reversed).unwrap().encode());
    assert_eq!(
        diff.encode(),
        a.difference(&reach(&reversed).unwrap()).encode()
    );
    assert_eq!(a.difference(&a), Difference::default());
    for value in b.0.values() {
        decode_executable(value).unwrap();
    }
    after.queries.get_mut(&QueryId(1)).unwrap().inputs.clear();
    assert!(
        b.difference(&reach(&after).unwrap())
            .changed
            .contains_key(&Capability::Rule(RuleId(1)))
    );
}

#[test]
fn t_follow_10_uses_existing_contracts_and_reference_resolution() {
    use commonfabric_core_store::instances::PatternReference;
    use commonfabric_core_verify::upgrade::{ConsumerContract, UpgradeRejection};

    let a = plan(1, 1);
    let mut b = a.clone();
    b.interface.sender_handlers.insert(HandlerId(11));
    let old = verify_plan(&a).unwrap();
    let next = verify_plan(&b).unwrap();
    let lineage = a.header.lineage;
    let lock = fixture_lock(lineage);
    let mut input = UpgradeCheckInput::new(
        &old,
        &next,
        LockUpgradeInput {
            current: &lock,
            candidate: &lock,
        },
    );
    let consumer = LineageId([33; 32]);
    let contract = |id| ConsumerContract {
        consumer,
        bound: &old,
        verbs: [VerbId(id)].into(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    };
    let broken = [contract(1)];
    input.consumers = &broken;
    assert!(
        matches!(Carry::check(&input),Err(UpgradeRejection::ConsumerContractBroken(id)) if id==consumer)
    );
    let preserved = [contract(2)];
    input.consumers = &preserved;
    let carry = Carry::check(&input).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    store.prepare_instances().unwrap();
    store.install_plan(&a).unwrap();
    let reference = PatternReference {
        home: SOURCE,
        hash: old.hash().0,
        lineage: lineage.0,
        inputs: Default::default(),
    };
    store.write(|w| w.register_pattern(&reference)).unwrap();
    store.install_plan(&b).unwrap();
    store.write(|w| carry.advance(w)).unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|s| s.current_pattern(&reference))
            .unwrap(),
        next.hash()
    );
}

#[test]
fn different_publisher_and_pointers_wait_for_an_owner() {
    let first_key = SigningKey::from_seed(&[1; 32]);
    let second_key = SigningKey::from_seed(&[2; 32]);
    let a = plan(1, 1);
    let b = plan(2, 3);
    let old = verify_plan(&a).unwrap();
    let next = verify_plan(&b).unwrap();
    let first = statement(&first_key, 1, 1, None, release(&old));
    let second = statement(&second_key, 2, 1, None, release(&next));
    let target = publication(&[&second]).unwrap();
    let deprecate = |map| {
        statement(
            &first_key,
            1,
            1,
            Some(&first),
            Action::Deprecate {
                note: "see also".into(),
                replacement: Some(Pointer {
                    source_space: MlDsa65Did::from_digest(SOURCE),
                    lineage: [2; 32],
                    map,
                }),
            },
        )
    };
    let pointer = publication(&[&first, &deprecate(None)]).unwrap();
    let mapped = publication(&[
        &first,
        &deprecate(Some(ReplacementMap {
            publisher: second_key.did().clone(),
            number: 1,
            sinks: vec![(1, 3)],
            verbs: vec![],
        })),
    ])
    .unwrap();
    let f = Follow {
        installed_number: 1,
        installed_digest: Some(first.digest().unwrap()),
        ..follow(&first_key)
    };
    let mut store = Store::open_in_memory().unwrap();
    store
        .set_member(Subject::Principal(SECOND), Some(Role::Owner))
        .unwrap();
    let apply = || Apply::Owner(SECOND, store.members());
    assert!(
        pointer
            .replacement(f, NOW, apply(), (&old, old.hash()), &target, &next)
            .is_none()
    );
    assert!(
        mapped
            .replacement(f, NOW, Apply::Auto, (&old, old.hash()), &target, &next)
            .is_none()
    );
    assert!(
        mapped
            .replacement(
                f,
                NOW,
                Apply::Owner(OWNER, store.members()),
                (&old, old.hash()),
                &target,
                &next
            )
            .is_none()
    );
    assert_eq!(
        mapped
            .replacement(f, NOW, apply(), (&old, old.hash()), &target, &next)
            .unwrap()
            .actor(),
        SECOND
    );
}

#[test]
fn retained_rules_keep_their_installer_and_only_new_rules_use_the_follow() {
    let mut before = plan(1, 1);
    let relation = RelationId(5);
    before.relations.insert(
        relation,
        RelationDef {
            row_type: ROW,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            source: RelationSource::Stored,
            fields: Default::default(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
        },
    );
    let query = QueryId(1);
    before.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: ROW,
                operator: Operator::Scan { relation },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: ROW,
            },
            viewer_dependent: false,
            inputs: [ViewInput::Relation { relation }].into(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    let rule = RuleDef {
        query,
        trigger: RuleTrigger::Change,
        handler: HandlerId(11),
        principal: RulePrincipal::InstanceOwner,
        mode: RuleMode::LatestState,
        budget: RuleBudget {
            fuel: 1000,
            effects: 1,
            interval_seconds: 1,
        },
    };
    before.rules.insert(RuleId(1), rule.clone());
    let mut after = before.clone();
    after.rules.insert(RuleId(2), rule);
    let old = verify_plan(&before).unwrap();
    let new = verify_plan(&after).unwrap();
    let lock = fixture_lock(old.header.lineage);
    let input = UpgradeCheckInput::new(
        &old,
        &new,
        LockUpgradeInput {
            current: &lock,
            candidate: &lock,
        },
    );
    let carry = Carry::check(&input).unwrap();
    let added = Installer::Follow([7; 32]);
    let prior = Installer::Principal(SECOND);
    assert!(carry.installers(&Installers::new(), added).is_none());
    let installed = carry
        .installers(&Installers::from([(RuleId(1), prior)]), added)
        .unwrap();
    assert_eq!(
        installed,
        Installers::from([(RuleId(1), prior), (RuleId(2), added)])
    );
}
