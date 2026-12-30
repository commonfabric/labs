//! Builds two independent checkpoints and cuts over one lineage twice.

use super::*;
use commonfabric_core_exec::space_instance::{
    CompiledSave, Recompile, SaveCondition, SaveRequest, SaveResult,
};
use commonfabric_core_exec::{
    follow_upgrade_statement,
    upgrade::{
        UpgradeEngine, UpgradeEvent, UpgradeSpace,
        follow::{Material, Occasion},
    },
    verified_follow_record, verify_publication,
};
use commonfabric_core_identity::{
    MlDsa65Did, SigningKey,
    releases::{Action, PublicationStatement, Statement},
};
use commonfabric_core_ir::plan::{ExecutablePlan, Exit, FunctionId, HandlerId, TypeDef, VerbId};
use commonfabric_core_store::space::follow::{Mode, Origin, Settings, StandingScope, Target};
use commonfabric_core_verify::{
    upgrade::{LockScope, LockSnapshot, LockUpgradeInput, UpgradeCheckInput},
    verify_plan,
};

/// A plan with one verb and no rows.
fn plan() -> ExecutablePlan {
    let mut p = fixture::fixture();
    p.templates.clear();
    p.relations.clear();
    p.queries.clear();
    p.views.clear();
    p.functions = vec![p.functions[1].clone()];
    let function = &mut p.functions[0];
    function.body.instructions.clear();
    function.body.exit = Exit::Return { value: None };
    function.effects = Default::default();
    let mut handler = p.handlers.remove(&fixture::HANDLER).unwrap();
    handler.bound = false;
    handler.function = FunctionId(0);
    handler.exported_verb = Some(VerbId(1));
    handler.effects = Default::default();
    p.handlers.insert(HandlerId(2), handler);
    let mut verb = p.interface.verbs.remove(&VerbId(0)).unwrap();
    verb.handler = HandlerId(2);
    verb.effects = Default::default();
    p.interface.verbs.insert(VerbId(1), verb);
    p
}

/// Creates a space with a version that an owner saved, and with the one that
/// the server compiled from the same source later.
pub fn recompiled(file: &str, edit_bundle: bool) -> Result<(), Box<dyn std::error::Error>> {
    let owner = PrincipalId([1; 32]);
    let new = plan();
    let mut old = new.clone();
    old.types.push(TypeDef::Bool);
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), b"export default 1;".to_vec())].into(),
        lock: b"{}".to_vec(),
    };
    let lineage = new.header.lineage;
    let names = [
        (1, LockScope::Export, Some("add")),
        (2, LockScope::Handler, Some("add")),
    ];
    let lock = LockSnapshot::new(lineage, names, Default::default()).unwrap();
    let [old, new] = [&old, &new].map(|plan| {
        [SourcePlan {
            plan,
            entry: &files.entry,
            export: "default",
            debug: None,
        }]
    });
    let compiled = |plans, compiler_version, previous_lock| CompiledSave {
        plans,
        files: &files,
        compiler_version,
        lock: &lock,
        previous_lock,
        consumers: &[],
        diagnostics: vec![],
        recompiled: None,
        created: Default::default(),
    };
    let mut space = SpaceInstance::create(
        Store::open(file)?,
        Genesis {
            space_id: [9; 32],
            first_owner: owner,
            root_lineage: Some(lineage),
            created_at_ms: 10,
        },
        false,
    )?;
    let request = SaveRequest {
        client_event_id: &[1; 16],
        expected_plan_hash: None,
        condition: SaveCondition::Absent,
        check: false,
        branch: None,
        now_ms: 11,
    };
    let session = Session {
        principal: owner,
        session_signing_key: owner.0,
        acts_for: false,
    };
    let first = space.save(session, request, || Ok(compiled(&old, "1", None)));
    let SaveResult::Saved { saved: first, .. } = first.map_err(|e| format!("{e:?}"))? else {
        return Err("The first version was not saved".into());
    };
    let second = compiled(&new, "2", Some((first.bundle_id, &lock)));
    let second = space
        .install_recompiled(first, &[2; 32], 12, second)
        .map_err(|e| format!("{e:?}"))?
        .map_err(|declined| declined.reason)?;
    if edit_bundle {
        // A source edit that keeps the executable updates the same history entry.
        let edited = SourceFiles {
            entry: files.entry.clone(),
            modules: [(files.entry.clone(), b"export default 1; // edit".to_vec())].into(),
            lock: files.lock.clone(),
        };
        let edit = SaveRequest {
            client_event_id: &[3; 16],
            condition: SaveCondition::Revision(second.revision),
            now_ms: 13,
            ..request
        };
        let saved = space.save(session, edit, || {
            Ok(CompiledSave {
                files: &edited,
                ..compiled(&new, "2", Some((second.bundle_id, &lock)))
            })
        });
        let SaveResult::Saved { .. } = saved.map_err(|e| format!("{e:?}"))? else {
            return Err("The edited bundle was not saved".into());
        };
        return Ok(());
    }
    // The owner repeats the same transition with the same source. Only
    // the first occurrence belongs to the server.
    for (n, plans) in [(3, &old), (4, &new)] {
        let again = SaveRequest {
            client_event_id: &[n; 16],
            condition: SaveCondition::None,
            now_ms: i64::from(n) + 10,
            ..request
        };
        let saved = space.save(session, again, || {
            Ok(compiled(plans, "2", Some((second.bundle_id, &lock))))
        });
        let SaveResult::Saved { .. } = saved.map_err(|e| format!("{e:?}"))? else {
            return Err("The repeated version was not saved".into());
        };
    }
    let last = Recompile {
        plan: second.plan_hash,
        bundle: second.bundle_id.unwrap(),
        build: "3".into(),
        starts: 1,
        time_ms: 13,
        refused: Some("main.ts does not compile".into()),
    };
    Ok(space.record_recompile(lineage, &last)?)
}

pub fn create(
    file: &str,
    import: Option<commonfabric_core_ir::plan::PlanHash>,
) -> Result<(), Box<dyn std::error::Error>> {
    let publisher = SigningKey::from_seed(&[21; 32]);
    let successor = SigningKey::from_seed(&[22; 32]);
    let server = SigningKey::from_seed(&[23; 32]);
    let owner = PrincipalId([1; 32]);
    let space = [9; 32];
    let source = [8; 32];
    let mut p = plan();
    let lineage = p.header.lineage;
    if let Some(hash) = import {
        use commonfabric_core_ir::plan::{
            SiteId, SubPlanMode, SubPlanTarget, SubPlanUse, SubPlanUseId,
        };
        p.sub_plans.insert(
            SubPlanUseId(0),
            SubPlanUse {
                site: SiteId([4; 32]),
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
            },
        );
    }
    let mut initial = p.clone();
    initial.types.push(TypeDef::Bool);
    let mut added = p.clone();
    added.interface.sender_handlers.insert(HandlerId(2));
    let base = verify_plan(&initial).unwrap();
    let old = verify_plan(&p).unwrap();
    let next = verify_plan(&added).unwrap();
    let lock = LockSnapshot::new(
        lineage,
        [
            (1, LockScope::Export, Some("add")),
            (2, LockScope::Handler, Some("add")),
        ]
        .into_iter()
        .chain(import.map(|_| (3, LockScope::Site, Some("child")))),
        p.sub_plans.values().map(|sub| (3, sub.site)).collect(),
    )
    .unwrap();
    let locks = || LockUpgradeInput {
        current: &lock,
        candidate: &lock,
    };
    let open = |name: &str, space_id, first_owner| {
        SpaceInstance::create(
            Store::open(name)?,
            Genesis {
                space_id,
                first_owner,
                root_lineage: None,
                created_at_ms: 0,
            },
            true,
        )?
        .into_store()
    };
    let path = format!("{file}.source");
    let mut home = open(&path, source, PrincipalId(publisher.did().digest()))?;
    home.prepare_instances()?;
    home.install_plan(&next)?;
    drop(home);
    let db = rusqlite::Connection::open(&path)?;
    let number = 1u64.to_be_bytes();
    let mut previous = None;
    for (key, action) in [
        (
            &publisher,
            Action::Release {
                plan: next.hash().0,
                subplans: vec![],
                lock: content_hash(b"lock"),
                bundle: None,
                revision: 1,
                base: 0,
                issued_at_ms: 1,
            },
        ),
        (
            &publisher,
            Action::Deprecate {
                note: "See successor".into(),
                replacement: None,
            },
        ),
        (
            &publisher,
            Action::HandOver {
                successor: successor.did().clone(),
            },
        ),
        (
            &successor,
            Action::Retract {
                target: 1,
                reason: "Withdrawn".into(),
                issued_at_ms: 4,
            },
        ),
    ] {
        let signed = Statement::Publication(PublicationStatement {
            publisher: key.did().clone(),
            source_space: MlDsa65Did::from_digest(source),
            lineage: lineage.0,
            number: 1,
            previous,
            chain: vec![],
            action,
        })
        .sign(key)?;
        let time = 1 + db.last_insert_rowid();
        db.execute("INSERT INTO release_statements(lineage,recorded_at_ms,release_number,retraction,statement) VALUES(?,?,?,?,?)",
            rusqlite::params![lineage.0,time,(time==1).then_some(number),(time==4).then_some(number),signed.encode()?])?;
        previous = Some(signed.digest()?);
    }
    db.execute(
        "INSERT INTO publications VALUES(?,?,0,1,?,?)",
        rusqlite::params![lineage.0, successor.did().digest(), number, next.hash().0],
    )?;
    drop(db);
    let home = Store::open(&path)?;
    let entries = home.list_release_statements(lineage.0)?;
    let publication = verify_publication!(&entries[..1]).unwrap();
    let mut store = open(file, space, owner)?;
    store.prepare_instances()?;
    store.install_plan(&base)?;
    if let Some(hash) = import {
        commonfabric_core_exec::space_instance::following::retain_imports(
            &mut store,
            vec![(
                hash,
                commonfabric_core_ir::plan::encode_executable(&fixture::fixture())?,
            )],
        )?;
    }
    let id = store.configured_instance(lineage)?;
    store.write(|w| {
        w.create_instance(
            Instance {
                id,
                lineage,
                plan: base.hash(),
                owner: None,
            },
            &Default::default(),
        )
    })?;
    let event = |ingress| UpgradeEvent {
        actor: owner,
        ingress,
        now_ms: 10,
        source: None,
    };
    let finish = |mut engine: UpgradeEngine<'_, '_>| {
        while !engine.ready() {
            engine.wait_for_batch().unwrap();
            engine.turn().unwrap();
        }
        engine.cutover().unwrap();
    };
    {
        let mut upgrades = UpgradeSpace::open(&mut store, space, lineage).unwrap();
        finish(
            UpgradeEngine::begin(
                &mut upgrades,
                UpgradeCheckInput::new(&base, &old, locks()),
                event(1),
                Default::default(),
            )
            .unwrap(),
        );
    }
    if import.is_some() {
        return Ok(());
    }
    let origin = Origin {
        owner,
        delegate: None,
        position: 1,
        recorded_at_ms: 2,
    };
    let settings = Settings {
        mode: Mode::Auto,
        hold_ms: 0,
        keeps_source: false,
    };
    let target = Target {
        source_space: source,
        publisher: PrincipalId(publisher.did().digest()),
        lineage: lineage.0,
    };
    store.write(|w| {
        w.record_standing_follow(origin, StandingScope::default(), settings, &[target])
    })?;
    let follow = store.list_follows()?[0];
    let proof = publication
        .admit(
            follow,
            Occasion {
                space,
                staged_revision: 1,
                current_revision: 1,
                now_ms: 10,
            },
            Some(&old),
            Material {
                plan: &next,
                lock: b"lock",
                subplans: &[],
                bundle: None,
            },
        )
        .unwrap();
    let signed = follow_upgrade_statement!(&proof, server.did(), 2).sign(&server)?;
    let verified = verified_follow_record!(&proof, &signed, server.did(), 2).unwrap();
    {
        let mut upgrades = UpgradeSpace::open(&mut store, space, lineage).unwrap();
        finish(
            UpgradeEngine::begin_follow(
                &mut upgrades,
                UpgradeCheckInput::new(&old, &next, locks()),
                event(2),
                None,
                verified,
                Default::default(),
            )
            .unwrap(),
        );
    }
    store.write(|w| w.record_upgrade_record(server.did(), &signed, proof.observation()))?;
    println!("{}", server.did());
    Ok(())
}
