//! File-backed D50 tests for shared subscriptions and published authority.

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/first_drawing.rs"]
mod first_drawing;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};
use commonfabric_core_exec::{
    roles::{Role, Subject},
    space_instance::PublishedRoles,
};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{
    Atom, Clearance, ExchangeRule, Label, LabelDictionary, ModulePolicy, PolicyRef, make_principal,
};
use commonfabric_core_server::{
    HostResult,
    auth::{did, hex},
    exec_core::{Bootstrap, PublishedExport, SpaceEngine, Worlds},
    http::PlanAssets,
    protocol::{SubscribeMessage, ViewWindow},
    queue::{CoreRead, SpaceCore, SpaceResources, ViewReply},
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::PrincipalId,
    labels::LabelStore,
    log::EventOutcome,
    schema::{RelationKey, Value},
    sequencer::{EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use fixture::*;
use std::{collections::BTreeMap, sync::Arc};

fn principal(n: u32) -> PrincipalId {
    let mut id = [0; 32];
    id[..4].copy_from_slice(&n.to_be_bytes());
    PrincipalId(id)
}

#[test]
fn t_label_43_point_facts_keep_the_stored_class_constant() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("roles"))?;
    let founder = principal(0);
    store.set_member(Subject::Principal(founder), Some(Role::Owner))?;
    let plan = fixture();
    let mut engine = SpaceEngine::new(
        install(dir.path(), &plan)?,
        vec![founder],
        Default::default(),
    )
    .with_space([3; 32]);
    engine.open(&mut store)?;
    let reader = engine.head_reader();
    let mut labels = LabelStore::open(&store)?;
    let policy = |space| PolicyRef {
        module: [1; 32],
        digest: [2; 32],
        symbol: "read".into(),
        space,
    };
    let spaces = [[3; 32], [4; 32]];
    let label = Label {
        confidentiality: vec![
            spaces
                .map(|space| Atom::ModulePolicy(Box::new(policy(space))))
                .to_vec(),
        ],
        integrity: vec![],
    };
    let class = labels.write(&mut store, |tx| tx.intern_class(label.clone()))?;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let row = Row {
        id: [88; 32],
        owner: *store.configured_instance(plan.header.lineage)?.as_bytes(),
        partition: 0,
        issuer: None,
        labels: commonfabric_core_store::binding::RowLabels {
            declared: class,
            ..Default::default()
        },
        expiry: None,
        version: 1,
        occurrence: None,
        fields: [(0, Value::Int(7))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: store
            .indexes(key)?
            .into_iter()
            .map(|index| (index, class))
            .collect(),
    };
    store.write(|w| w.upsert(key, &row))?;
    let mut dictionary = LabelDictionary::new();
    dictionary.install_exchange(
        spaces
            .map(|space| ModulePolicy {
                reference: policy(space),
                rules: vec![ExchangeRule::Reader],
            })
            .to_vec(),
    );
    let stored = dictionary.intern(label.clone())?;
    let viewer = principal(1);
    let name = did(&viewer.0);
    let mut admits = |a: &PublishedRoles, b: &PublishedRoles| {
        let mut facts = vec![Atom::User(name.clone())];
        for (space, roles) in spaces.into_iter().zip([a, b]) {
            facts.extend(commonfabric_core_exec::cfc::reader_fact(
                space,
                &name,
                roles.role(viewer),
            ));
        }
        let clearance = Clearance::new(&make_principal(0, &facts), &[], Default::default());
        dictionary.can_access_id(&clearance, &stored).unwrap()
    };
    let mut a = PublishedRoles::default();
    let mut b = PublishedRoles::default();
    let own = Subject::Principal(viewer);
    let bytes = rmp_serde::to_vec(&label)?;
    assert!(!admits(&a, &b));
    for i in 1..10_000 {
        let subject = Subject::Principal(principal(i));
        if i <= 9 {
            store.set_member(subject, Some(Role::Reader))?;
        } else if i == 10 {
            // Replay a directory journal in bounded batches. Publication still
            // receives a single subject at a time, including revocations.
            use commonfabric_core_store::members::{Cause, Change};
            let mut records = store.authority_records()?;
            let mut entry = serde_json::to_value(&records[0])?;
            for n in 10..10_000 {
                let position = records.last().unwrap().position + 1;
                entry["position"] = position.into();
                entry["change"] = serde_json::to_value(Change {
                    position,
                    entry_id: u128::from(n).to_be_bytes(),
                    actor: None,
                    subject: Subject::Principal(principal(n)),
                    before: None,
                    after: Some(Role::Reader),
                    cause: Cause::Projection,
                    evidence: None,
                })?;
                records.push(serde_json::from_value(entry.clone())?);
            }
            for batch in records.chunks(500) {
                let end = batch.last().unwrap().position as usize;
                store.restore_authority(&records[..end])?;
            }
        }
        engine.publish_authority(&store, &labels, &[subject])?;
        if [2, 10, 10_000].contains(&(i + 1)) {
            let snapshot = reader.load().unwrap();
            assert!(snapshot.roles.lookup(viewer).1 <= 33);
            assert!(admits(&snapshot.roles, &b));
            store.set_member(own, None)?;
            engine.publish_authority(&store, &labels, &[own])?;
            let revoked = reader.load().unwrap();
            assert!(revoked.roles.lookup(viewer).1 <= 33);
            assert!(revoked.reader_fact(viewer).is_none());
            assert!(!admits(&revoked.roles, &b));
            assert!(admits(&snapshot.roles, &b));
            store.set_member(own, Some(Role::Writer))?;
            engine.publish_authority(&store, &labels, &[own])?;
            a = reader.load().unwrap().roles.clone();
            assert!(admits(&a, &b));
            assert_eq!(
                store.read(|s| s.get(key, &row.id))?.unwrap().labels,
                row.labels
            );
            let reopened = LabelStore::open(&store)?;
            let shape = reopened.class_shape(class).unwrap();
            assert_eq!(
                rmp_serde::to_vec(&Label {
                    confidentiality: shape.confidentiality().to_vec(),
                    integrity: vec![]
                })?,
                bytes
            );
        }
    }
    b.update(own, Some(Role::Reader));
    a.update(own, Some(Role::Sender));
    assert!(admits(&a, &b));
    b.update(own, None);
    assert!(!admits(&a, &b));
    a.update(Subject::Everyone, Some(Role::Owner));
    assert_eq!(a.role(viewer), Some(Role::Writer));
    assert!(admits(&a, &b));
    Ok(())
}

fn install(dir: &std::path::Path, plan: &ExecutablePlan) -> HostResult<Arc<PlanAssets>> {
    let hash = executable_hash(plan).unwrap();
    std::fs::write(
        dir.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(plan).unwrap(),
    )?;
    Ok(Arc::new(PlanAssets::catalog(dir, hash, &[])?))
}

fn request(instance: [u8; 32]) -> SubscribeMessage {
    SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: vec![8; 32],
        instance: instance.to_vec(),
        view: VIEW.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 50,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    }
}

#[test]
fn t_view_28_row_turn_advances_all_active_windows_without_reset() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let order = vec![
        OrderKey {
            column: OrderColumn::Field { field: KEY },
            direction: Direction::Ascending,
        },
        OrderKey {
            column: OrderColumn::RowIdentity,
            direction: Direction::Ascending,
        },
    ];
    plan.relations.get_mut(&REL).unwrap().indexes.insert(
        SearchIndexId(9),
        IndexDef::Ordered {
            keys: order.clone(),
        },
    );
    let query = plan.queries.get_mut(&QueryId(1)).unwrap();
    query.parameters.clear();
    query.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Window {
            from: query.output.clone(),
            spec: Window {
                order,
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        },
    });
    query.output.node = NodeId(1);
    plan.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: 50 },
    };
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let hash = executable_hash(&plan).unwrap();
    let mut store = Store::open(dir.path().join("space"))?;
    let actors: Vec<_> = (1..=17)
        .map(|n| ActingSession {
            id: SessionId(n),
            principal: principal(n as u32),
        })
        .collect();
    for actor in &actors {
        store.set_member(
            Subject::Principal(actor.principal),
            Some(if actor.id == SessionId(1) {
                Role::Owner
            } else {
                Role::Writer
            }),
        )?;
    }
    let mut core = SpaceEngine::new(
        install(dir.path(), &plan)?,
        actors.iter().map(|a| a.principal).collect(),
        Default::default(),
    )
    .with_space([8; 32]);
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    core.open(&mut store)?;
    let instance = *store.configured_instance(key.lineage)?.as_bytes();
    let mut labels = LabelStore::open(&store)?;
    let mut worlds = Worlds::default();
    let indexes = store.indexes(key)?;
    let row = |n: u32| Row {
        id: principal(n).0,
        owner: instance,
        partition: 0,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 1,
        occurrence: None,
        fields: [(KEY.0, Value::Int(n.into()))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: indexes.iter().cloned().map(|index| (index, 0)).collect(),
    };
    for offset in (0..10_000).step_by(250) {
        store.write(|w| {
            for n in offset + 1..=offset + 250 {
                w.upsert(key, &row(n))?;
            }
            Ok(())
        })?;
    }
    core.load_relations(&store, hash, [REL].into())?;
    for actor in &actors {
        let request = request(instance);
        core.prepare_view(&mut store, &labels, *actor, &request)?;
        let seq = Sequencer::open(&mut store, Default::default())?;
        let read = CoreRead {
            sequencer: &seq,
            labels: &mut labels,
            worlds: &mut worlds,
        };
        let ViewReply::Delivery(first) = core.subscribe(read, *actor, request)? else {
            panic!("subscription refused")
        };
        let changes = commonfabric_core_abi::decode_projection(&first.rows, false)
            .ok_or("Invalid projection")?;
        let placed = changes
            .values()
            .flatten()
            .filter(|e| matches!(e, commonfabric_core_exec::client::views::Edit::Place { .. }))
            .count();
        assert_eq!(placed, 50);
    }
    let reader = core.head_reader();
    let old = reader.load().unwrap();
    let mut seq = Sequencer::open(&mut store, Default::default())?;
    for turn in 1..=2 {
        let event = QueuedEvent {
            ingress: turn,
            principal: actors[16].principal.0,
            target: instance.to_vec(),
            retry_key: None,
            plan_hash: hash.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
        };
        let mut updated = row(1);
        updated.fields.insert(KEY.0, Value::Int(-(turn as i64)));
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            std::thread::scope(|scope| {
                let head = scope.spawn(|| reader.load().unwrap()).join().unwrap();
                assert_eq!(
                    head.root.positions().batch,
                    old.root.positions().batch + turn - 1
                );
            });
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            overlay.upserts.push((key, updated.clone()));
            Ok(overlay)
        };
        let report = seq.submit(vec![event], &mut run, Default::default())?;
        assert_eq!(report.changed, [(key, principal(1).0)]);
        seq.store().take_work();
        let exports = BTreeMap::from([(
            Text::from("items"),
            PublishedExport {
                export_rev: turn,
                output: Err(UnavailableReason::Refused),
            },
        )]);
        let delivery = core.row_committed(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut worlds,
                admission_work: Default::default(),
            },
            &report,
            exports,
        )?;
        assert!(delivery.disconnect.is_empty());
        assert_eq!(delivery.frames.len(), actors.len());
        for actor in &actors {
            assert_eq!(delivery.frames[&actor.id].deltas.len(), 1);
        }
        let current = reader.load().unwrap();
        assert_eq!(current.exports[&Text::from("items")].export_rev, turn);
        let value = |root: &commonfabric_core_store::image::Root| {
            let source = root.relation(key).unwrap();
            source
                .row(source.slot(&principal(1).0).unwrap())
                .unwrap()
                .fields[&KEY.0]
                .clone()
        };
        assert_eq!(value(&old.root), Value::Int(1));
        assert_eq!(value(&current.root), Value::Int(-(turn as i64)));
        assert!(seq.store().take_work().rows_decoded <= 50 * actors.len() as u64);
    }
    Ok(())
}

#[test]
fn t_view_28_link_release_retains_blob_and_checks_only_changed_destinations() {
    use commonfabric_core_exec::client::views;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_server::exec_core::{LinkResolver, LinkWindow, Target};
    use commonfabric_core_store::schema::BlobRef;
    use std::{
        collections::BTreeSet,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Resolver(AtomicUsize);
    impl LinkResolver for Resolver {
        fn inside(&self, _: ActingSession, id: [u8; 32]) -> Option<String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            (id == [7; 32]).then(|| "cf://example".into())
        }
        fn outside(&self, url: &str) -> bool {
            url == "https://example.org"
        }
    }

    let actor = ActingSession {
        id: SessionId(1),
        principal: principal(1),
    };
    let mut plan = fixture();
    let holes = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().holes;
    holes.insert(
        HoleId(0),
        Hole {
            field: KEY,
            ty: REF,
            sink: SinkClass::InsideLink,
        },
    );
    holes.insert(
        HoleId(1),
        Hole {
            field: COUNT,
            ty: INT,
            sink: SinkClass::OutsideLink,
        },
    );
    let blob = Value::Blob(Box::new(BlobRef {
        space: [8; 32],
        hash: [9; 32],
        size: 17,
        media_type: "text/plain".into(),
        upload: None,
    }));
    let field = |value, label| views::Field {
        value: Some(value),
        labels: vec![label],
        wrapped: false,
        reason: None,
        references: Default::default(),
    };
    let mut output = views::Output::default();
    for id in 1..=50 {
        let label = Label {
            integrity: vec![commonfabric_core_kernel::links::direct_event(did(&actor
                .principal
                .0))],
            ..Default::default()
        };
        output.rows.push(views::Row {
            id: Id::from_bytes([id; 32]),
            label: Default::default(),
            fields: [
                (0, field(Value::Ref([7; 32]), Label::default())),
                (
                    1,
                    field(Value::Text(b"https://example.org".to_vec()), label),
                ),
                (2, field(blob.clone(), Label::default())),
            ]
            .into(),
        });
    }
    let resolver = Resolver(AtomicUsize::new(0));
    let mut window = LinkWindow::default();
    let mut release = |output: views::Output| {
        let mut image = views::Image::from([((VIEW, 0), output)]);
        let mut targets = BTreeSet::new();
        window.release(&plan, actor, Some(&resolver), &mut image, &mut targets);
        assert!(targets.contains(&Target::Handle([7; 32])));
        image.remove(&(VIEW, 0)).unwrap()
    };
    let first = release(output.clone());
    assert_eq!(
        first.rows[0].fields[&1].value,
        Some(Value::Opaque(b"https://example.org".to_vec()))
    );
    assert_eq!(first.rows[0].fields[&2].value, Some(blob));
    assert_eq!(first, release(output.clone()));
    assert_eq!(resolver.0.load(Ordering::Relaxed), 50);
    output.rows[0].fields.get_mut(&0).unwrap().value = Some(Value::Ref([8; 32]));
    output.rows[0].fields.get_mut(&1).unwrap().labels = vec![Label::default()];
    let second = release(output);
    for id in [0, 1] {
        assert_eq!(
            second.rows[0].fields[&id].value,
            Some(Value::Opaque(vec![]))
        );
    }
    assert_eq!(resolver.0.load(Ordering::Relaxed), 51);
}

#[test]
fn t_view_28_shared_handles_and_wishes_retarget_by_revision() {
    use commonfabric_core_exec::{
        eval::invalidation::{Bindings, ExportRevision},
        subs::handles::Handles,
    };
    use commonfabric_core_server::exec_core::Target;
    let mut handles = Handles::default();
    let first = Target::Handle([1; 32]);
    let next = Target::Handle([2; 32]);
    for row in [1, 2] {
        handles.replace(row, [first.clone()].into());
    }
    assert_eq!(handles.take_changes(), [(first.clone(), true)].into());
    handles.replace(1, [next.clone()].into());
    assert_eq!(handles.count(&first), 1);
    assert_eq!(handles.take_changes(), [(next, true)].into());
    handles.replace(2, Default::default());
    assert_eq!(handles.take_changes(), [(first, false)].into());
    let mut deps = Bindings::default();
    let mut stamp = ExportRevision {
        space: [1; 32],
        instance: [3; 32],
        generation: 1,
        plan: PlanHash([1; 32]),
        export_rev: 1,
        loaded: 0,
        authority: Default::default(),
        roles: 0,
        clock: 0,
    };
    let input = InputId(0);
    assert!(deps.bind(input, Some(stamp.clone())));
    let position = deps.position(input);
    stamp.export_rev += 1;
    assert!(deps.bind(InputId(1), Some(stamp.clone())));
    assert_eq!(deps.position(input), position);
    assert!(deps.bind(input, Some(stamp.clone())));
    assert!(!deps.bind(input, Some(stamp.clone())));
    stamp.loaded += 1;
    assert!(deps.bind(input, Some(stamp.clone())));
    stamp.space = [2; 32];
    assert!(deps.bind(input, Some(stamp.clone())));
    stamp.authority.grants += 1;
    assert!(deps.bind(input, Some(stamp)));
    assert!(deps.bind(input, None));
    assert!(!deps.bind(input, None));
}

fn producer_plan() -> ExecutablePlan {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let unrelated = RelationId(1);
    let mut def = plan.relations[&REL].clone();
    def.row_type = TypeId(plan.types.len() as u32);
    plan.types.push(plan.types[ROW.0 as usize].clone());
    plan.relations.insert(unrelated, def);
    let name = |value: &str| ExportName {
        current: value.into(),
        former: Default::default(),
    };
    plan.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: name("count"),
            row_type: ROW,
            label: LabelExpr::Dynamic,
            fields: [(
                ExportFieldId(0),
                ExportField {
                    name: name("value"),
                    field: KEY,
                    ty: field(INT),
                },
            )]
            .into(),
        },
    );
    plan
}

fn consumer_plan(source: WishSource, name: &str) -> ExecutablePlan {
    let mut consumer = fixture();
    let input = InputId(9);
    consumer.inputs.insert(
        input,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source,
                name: name.into(),
            }),
        },
    );
    consumer
}

fn read_count(
    head: &commonfabric_core_server::exec_core::PublishedSpaceHead,
    principal: PrincipalId,
    name: &str,
) -> Result<commonfabric_core_exec::Value, commonfabric_core_exec::wish::Unavailable> {
    use commonfabric_core_exec::{World, cfc::Session, eval::Evaluator};
    use commonfabric_core_ir::identity::SpaceIdentity;
    let home = head.space == principal.0;
    let consumer = consumer_plan(
        if home {
            WishSource::Home
        } else {
            WishSource::Space
        },
        name,
    );
    let verified = commonfabric_core_verify::verify_plan(&consumer).unwrap();
    let input = InputId(9);
    let mut world = World::default();
    if home {
        head.attach_home(principal, &mut world);
    } else {
        head.attach_space(principal, &mut world);
    }
    let mut dictionary = LabelDictionary::new();
    let viewer = Session::authenticated(
        did(&principal.0).as_str().into(),
        dictionary.public(),
        Clearance::new(&make_principal(0, &[]), &[], Default::default()),
        vec![],
        vec![],
        0,
    );
    Evaluator::new(
        &verified,
        &world,
        &viewer,
        &SpaceIdentity::new(&[3; 32]),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .wish(input, &mut dictionary)
    .map(|v| (*v.value).clone())
}

#[test]
fn ordinary_producer_invalidates_only_relevant_published_exports() -> HostResult<()> {
    check_producer(true)
}

#[test]
fn published_exports_advance_before_root_designation() -> HostResult<()> {
    check_producer(false)
}

fn check_producer(designated: bool) -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let principal = principal(1);
    let plan = producer_plan();
    assert!(plan.inputs.is_empty());
    let mut db = Store::open(dir.path().join("producer"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut engine =
        SpaceEngine::new(install(dir.path(), &plan)?, vec![principal], seed).with_space([8; 32]);
    engine.open(&mut db)?;
    let instance = db.configured_instance(plan.header.lineage)?;
    let mut labels = LabelStore::open(&db)?;
    if designated {
        assert!(engine.designate(
            &mut db,
            &labels,
            ActingSession {
                id: SessionId(1),
                principal
            },
            b"root",
            Some(instance.as_bytes())
        )?);
    }
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let row = db.read(|s| s.scan_relation(key))?.pop().unwrap();
    let hash = executable_hash(&plan).unwrap();
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    let name = Text::from("count");
    let mut worlds = Worlds::default();
    let reader = engine.head_reader();
    for (ingress, relation) in [(1, REL), (2, RelationId(1)), (3, REL)] {
        let mut update = row.clone();
        if relation != REL {
            update.id = [77; 32];
        }
        update.fields.insert(0, Value::Int(42 + ingress as i64));
        let event = QueuedEvent {
            ingress,
            principal: principal.0,
            target: row.owner.to_vec(),
            retry_key: None,
            plan_hash: hash.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
        };
        let report = seq.submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay
                    .upserts
                    .push((RelationKey { relation, ..key }, update.clone()));
                Ok(overlay)
            },
            Default::default(),
        )?;
        assert_eq!(report.changed.len(), 1);
        let mut exports = BTreeMap::new();
        if ingress == 1 {
            exports.insert(
                name.clone(),
                PublishedExport {
                    export_rev: 50,
                    output: Ok(Default::default()),
                },
            );
        }
        engine.row_committed(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut worlds,
                admission_work: Default::default(),
            },
            &report,
            exports,
        )?;
        let head = reader.load().unwrap();
        if ingress < 3 {
            assert_eq!(head.export_revision(&name), Some(50));
            assert!(head.exports.contains_key(&name));
        } else {
            assert!(head.export_revision(&name).unwrap() > 50);
            assert!(!head.exports.contains_key(&name));
            if designated {
                assert_eq!(
                    read_count(&head, principal, "count"),
                    Ok(commonfabric_core_exec::Value::Int(45))
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_refused_home_export_leaves_other_names_readable() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let principal = principal(1);
    let mut plan = producer_plan();
    let second = ViewId(1);
    let mut view = plan.views[&VIEW].clone();
    view.template = None;
    plan.views.insert(second, view);
    let mut export = plan.interface.outputs[&VIEW].clone();
    export.name.current = "other".into();
    plan.interface.outputs.insert(second, export);
    let mut db = Store::open(dir.path().join("home"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut home = SpaceEngine::new(install(dir.path(), &plan)?, vec![principal], seed)
        .with_space(principal.0);
    home.open(&mut db)?;
    let root = db.configured_instance(plan.header.lineage)?;
    let mut labels = LabelStore::open(&db)?;
    assert!(home.designate(
        &mut db,
        &labels,
        ActingSession {
            id: SessionId(1),
            principal
        },
        b"root",
        Some(root.as_bytes())
    )?);
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    let report = commonfabric_core_store::sequencer::BatchReport {
        durable: seq.durable().clone(),
        ..Default::default()
    };
    home.row_committed(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut Worlds::default(),
            admission_work: Default::default(),
        },
        &report,
        [(
            Text::from("other"),
            PublishedExport {
                export_rev: 1,
                output: Err(UnavailableReason::Refused),
            },
        )]
        .into(),
    )?;
    let head = home.head_reader().load().unwrap();
    assert_eq!(
        read_count(&head, principal, "other"),
        Err(commonfabric_core_exec::wish::Unavailable::Refused)
    );
    assert_eq!(
        read_count(&head, principal, "count"),
        Ok(commonfabric_core_exec::Value::Int(42))
    );
    Ok(())
}

/// A wished window size controls the first view. The second scans every row.
fn wish_views(source: WishSource) -> ExecutablePlan {
    let mut consumer = consumer_plan(source, "count");
    let input = InputId(9);
    scan_template(&mut consumer, REL, ROW);
    let independent = ViewId(1);
    let mut other = consumer.views[&VIEW].clone();
    other.query = QueryId(2);
    other.template = Some(TemplateId(1));
    let mut template = consumer.templates[&TemplateId(0)].clone();
    template.view = independent;
    consumer.templates.insert(TemplateId(1), template);
    consumer.views.insert(independent, other);
    consumer
        .queries
        .insert(QueryId(2), consumer.queries[&QueryId(1)].clone());
    let query = consumer.queries.get_mut(&QueryId(1)).unwrap();
    query.parameters.push(Parameter {
        id: ParameterId(0),
        ty: INT,
        source: ParameterSource::Input { input },
    });
    query.viewer_dependent = true;
    query.inputs.insert(ViewInput::Binding { input });
    query.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Window {
            from: query.output.clone(),
            spec: Window {
                order: vec![OrderKey {
                    column: OrderColumn::RowIdentity,
                    direction: Direction::Ascending,
                }],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Parameter { id: ParameterId(0) },
            },
        },
    });
    query.output.node = NodeId(1);
    consumer.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    consumer
}

fn assert_subscription_end(
    delivery: &commonfabric_core_server::queue::BatchDelivery,
    generation: u64,
    session: SessionId,
    request_id: u32,
) -> HostResult<()> {
    use commonfabric_core_server::protocol::{
        FrameMessage, Refusal, RefusalMessage, ServerMessage,
    };

    let packets = delivery.subscription_ends(generation)?;
    assert_eq!(packets.len(), 1);
    let bytes = &packets[&session];
    assert_eq!(ServerMessage::decode_positioned(bytes)?.1, Some(generation));
    let (frame, ended) = FrameMessage::decode_batch(bytes)?;
    assert!(frame.deltas.is_empty());
    assert_eq!(
        ended,
        [RefusalMessage {
            seq: frame.seq,
            sub_id: 1,
            request_id,
            reason: Refusal::NotFound,
        }]
    );
    Ok(())
}

#[test]
fn export_only_refusal_ends_the_local_space_wish_and_keeps_its_sibling() -> HostResult<()> {
    check_export_refusal(RefusalCase::Direct)
}

#[test]
fn projected_wish_recovers_after_a_versioned_refusal() -> HostResult<()> {
    check_export_refusal(RefusalCase::Projected)
}

#[test]
fn projected_wish_recovers_after_withdrawal_overflows_the_queue() -> HostResult<()> {
    check_export_refusal(RefusalCase::ProjectedFull)
}

#[test]
fn projected_wish_recovers_after_withdrawal_on_an_invalidated_queue() -> HostResult<()> {
    check_export_refusal(RefusalCase::ProjectedInvalidated)
}

#[test]
fn backpressure_clears_a_refused_wish_and_resyncs_its_sibling() -> HostResult<()> {
    check_export_refusal(RefusalCase::Full)?;
    check_export_refusal(RefusalCase::AlreadyInvalidated)?;
    check_export_refusal(RefusalCase::AfterRemoval)
}

#[test]
fn reconnecting_one_subscription_leaves_its_siblings_request_in_the_old_session() {
    use commonfabric_core_exec::{Refusal, client::BrowserCore};

    let mut browser = BrowserCore::default();
    let mut a = baseline(&fixture());
    let mut b = a.clone();
    b.subscription.id = 2;
    b.request_id = 2;
    b.sequence = 2;
    browser.first(a.clone()).unwrap();
    browser.first(b.clone()).unwrap();

    a.session.id = vec![2];
    a.request_id = 3;
    a.sequence = 3;
    browser.first(a).unwrap();
    b.sequence = 4;
    assert_eq!(browser.first(b.clone()), Err(Refusal::InvalidInput));
    b.session.id = vec![2];
    assert_eq!(browser.first(b.clone()), Err(Refusal::InvalidInput));
    b.request_id = 4;
    browser.first(b).unwrap();
}

#[test]
fn a_live_replacement_keeps_the_refused_window_request_consumed() {
    use commonfabric_core_exec::{Refusal, client::BrowserCore};

    let mut browser = BrowserCore::default();
    let mut first = baseline(&fixture());
    browser.first(first.clone()).unwrap();
    browser.refusal(2, 1, 3, false, true).unwrap();
    first.sequence = 3;
    browser.first(first.clone()).unwrap();
    first.sequence = 4;
    first.request_id = 3;
    assert_eq!(browser.first(first), Err(Refusal::InvalidInput));
    assert_eq!(
        browser.refusal(4, 1, 2, false, true),
        Err(Refusal::InvalidInput)
    );
}

#[test]
fn overflow_clears_the_confirmed_window_after_a_refused_move() -> HostResult<()> {
    check_export_refusal(RefusalCase::DroppedRemoval {
        refused_window: true,
    })
}

#[test]
fn refusal_clears_both_items_after_overflow_drops_a_removal() -> HostResult<()> {
    check_export_refusal(RefusalCase::DroppedRemoval {
        refused_window: false,
    })
}

enum RefusalCase {
    Projected,
    ProjectedFull,
    ProjectedInvalidated,
    Direct,
    DroppedRemoval { refused_window: bool },
    Full,
    AlreadyInvalidated,
    AfterRemoval,
}

fn wish_list(plan: &mut ExecutablePlan) -> ViewId {
    let list = ViewId(2);
    // Keep the exported count scalar while the dependent list has two items.
    let Operator::Window { mut spec, .. } = plan.queries[&QueryId(1)].nodes[1].operator.clone()
    else {
        unreachable!()
    };
    spec.count = QueryArgument::Constant { id: ConstantId(0) };
    plan.views.insert(
        list,
        ViewDef {
            template: Some(TemplateId(2)),
            ..plan.views[&VIEW].clone()
        },
    );
    plan.templates.insert(
        TemplateId(2),
        TemplateDef {
            view: list,
            holes: Default::default(),
            root: TemplateNode::Fragment {
                children: vec![TemplateNode::List {
                    view: VIEW,
                    item: TemplateId(0),
                    key: plan.queries[&QueryId(1)].identity.clone(),
                    window: spec.clone(),
                }],
            },
        },
    );
    spec.count = QueryArgument::Constant { id: ConstantId(1) };
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    let query = plan.queries.get_mut(&QueryId(2)).unwrap();
    query.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Window {
            from: query.output.clone(),
            spec,
        },
    });
    query.output.node = NodeId(1);
    list
}

fn check_export_refusal(case: RefusalCase) -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let principal = principal(1);
    let actor = ActingSession {
        id: SessionId(1),
        principal,
    };
    let mut plan = wish_views(WishSource::Space);
    let independent = ViewId(1);
    plan.interface.outputs.insert(
        independent,
        producer_plan().interface.outputs.remove(&VIEW).unwrap(),
    );
    // A title makes the entire plan projection-only, as in the directory.
    let projected = matches!(
        case,
        RefusalCase::Projected | RefusalCase::ProjectedFull | RefusalCase::ProjectedInvalidated
    );
    if projected {
        let string = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::String);
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        let ty = FieldType {
            optional: true,
            ..field(string)
        };
        fields.insert(COUNT, ty.clone());
        let relation = plan.relations.get_mut(&REL).unwrap();
        let mut column = relation.fields[&KEY].clone();
        column.ty = ty;
        relation.fields.insert(COUNT, column);
        plan.templates
            .get_mut(&TemplateId(1))
            .unwrap()
            .holes
            .insert(
                HoleId(1),
                Hole {
                    field: COUNT,
                    ty: string,
                    sink: SinkClass::Title,
                },
            );
    }
    let dropped = matches!(case, RefusalCase::DroppedRemoval { .. });
    let resync = dropped
        || matches!(
            case,
            RefusalCase::AlreadyInvalidated
                | RefusalCase::ProjectedFull
                | RefusalCase::ProjectedInvalidated
        );
    let view = if dropped { wish_list(&mut plan) } else { VIEW };
    let mut db = Store::open(dir.path().join("space"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut engine =
        SpaceEngine::new(install(dir.path(), &plan)?, vec![principal], seed).with_space([8; 32]);
    engine.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    engine.open(&mut db)?;
    let instance = db.configured_instance(plan.header.lineage)?;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let mut row = db.read(|s| s.scan_relation(key))?.pop().unwrap();
    let mut removed = row.clone();
    removed.id = [1; 32];
    removed.fields.insert(0, Value::Int(41));
    if dropped {
        db.write(|writer| writer.upsert(key, &removed))?;
    }
    let mut labels = LabelStore::open(&db)?;
    assert!(engine.designate(&mut db, &labels, actor, b"root", Some(instance.as_bytes()))?);
    let mut dependent = request(*instance.as_bytes());
    dependent.view = view.0;
    dependent.request_id = 7;
    let sibling = SubscribeMessage {
        sub_id: 2,
        request_id: 8,
        view: independent.0,
        ..dependent.clone()
    };
    let requests = [dependent, sibling];
    for request in &requests {
        engine.prepare_view(&mut db, &labels, actor, request)?;
    }
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    let mut worlds = Worlds::default();
    use commonfabric_core_server::protocol::{FrameMessage, ServerMessage};
    let mut browser = commonfabric_core_abi::Core::default();
    let tick = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
    let paint = |browser: &mut commonfabric_core_abi::Core,
                 message: ServerMessage|
     -> HostResult<Vec<u8>> {
        let reply = browser.deliver(&message.encode()?);
        assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
        let render = browser.tick(&tick);
        assert!(render.starts_with(b"CRAB\x01\x00"), "{render:?}");
        Ok(render)
    };
    let mut baselines = Vec::new();
    for request in requests {
        let ViewReply::Delivery(mut first) = engine.subscribe(
            CoreRead {
                sequencer: &seq,
                labels: &mut labels,
                worlds: &mut worlds,
            },
            actor,
            request.clone(),
        )?
        else {
            panic!("expected a baseline")
        };
        first.seq = first.sub_id.into();
        baselines.push((request, first));
    }
    let advance = |browser: &mut commonfabric_core_abi::Core,
                   seq,
                   frame: commonfabric_core_server::queue::FrameDelivery| {
        paint(
            browser,
            ServerMessage::Frame(FrameMessage {
                seq,
                dictionaries: frame.dictionaries,
                deltas: frame.deltas,
                ..Default::default()
            }),
        )
    };

    let event = |ingress| QueuedEvent {
        ingress,
        principal: principal.0,
        target: row.owner.to_vec(),
        retry_key: None,
        plan_hash: executable_hash(&plan).unwrap().0,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 0,
        random_seed: [0; 32],
    };
    let mut prior = None;
    if dropped {
        let (report, batch) = engine.row_batch(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut worlds,
                admission_work: Default::default(),
            },
            vec![event(1)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.deletes.push((key, removed.id));
                Ok(overlay)
            },
            Default::default(),
        )?;
        assert_eq!(report.changed, [(key, removed.id)]);
        assert!(
            batch.frames[&actor.id]
                .deltas
                .iter()
                .any(|d| d.sub_id == 1 && !d.delta.is_empty())
        );
        prior = Some(batch);
    }
    let report = commonfabric_core_store::sequencer::BatchReport {
        durable: seq.durable().clone(),
        ..Default::default()
    };
    assert!(report.changed.is_empty());
    let publish = |engine: &mut SpaceEngine,
                   sequencer: &mut Sequencer,
                   labels: &mut LabelStore,
                   worlds: &mut Worlds,
                   export_rev,
                   output| {
        engine.row_committed(
            SpaceResources {
                sequencer,
                labels,
                worlds,
                admission_work: Default::default(),
            },
            &report,
            [(Text::from("count"), PublishedExport { export_rev, output })].into(),
        )
    };
    let mut delivery = publish(
        &mut engine,
        &mut seq,
        &mut labels,
        &mut worlds,
        report.durable.batch + 1,
        Err(UnavailableReason::Refused),
    )?;
    assert!(delivery.disconnect.is_empty());
    if projected {
        assert!(delivery.refusals.is_empty());
    } else {
        assert_subscription_end(&delivery, report.durable.generation, actor.id, 7)?;
    }
    let clear = &delivery.frames[&actor.id];
    assert_eq!(clear.deltas.len(), 1);
    assert_eq!(clear.deltas[0].sub_id, 1);
    let (render, next_seq) = if matches!(case, RefusalCase::Direct | RefusalCase::Projected) {
        for (_, first) in baselines {
            assert!(paint(&mut browser, ServerMessage::First(first))?.len() > 14);
        }
        (
            advance(&mut browser, 3, delivery.frames.remove(&actor.id).unwrap())?,
            4,
        )
    } else {
        use commonfabric_core_server::{
            protocol::SubscriptionDelta,
            queue::{BatchDelivery, FrameDelivery, Limits, SpaceConfig},
        };
        // A sibling delta at the current position occupies the only slot.
        // A second forces resynchronization even without the removal.
        let sibling = &baselines[1].1;
        let fill = || {
            let frame = FrameDelivery {
                deltas: vec![SubscriptionDelta {
                    sub_id: sibling.sub_id,
                    request_id: None,
                    positions: sibling.positions,
                    delta: vec![],
                }],
                ..Default::default()
            };
            BatchDelivery {
                frames: [(actor.id, frame)].into(),
                ..Default::default()
            }
        };
        let queued = match case {
            RefusalCase::DroppedRemoval { .. } => vec![prior.unwrap(), fill(), delivery],
            RefusalCase::Full | RefusalCase::ProjectedFull => vec![fill(), delivery],
            RefusalCase::AlreadyInvalidated | RefusalCase::ProjectedInvalidated => {
                vec![fill(), fill(), delivery]
            }
            RefusalCase::AfterRemoval => vec![delivery, fill(), fill()],
            RefusalCase::Direct | RefusalCase::Projected => unreachable!(),
        };
        let config = SpaceConfig {
            id: vec![8; 32],
            database: dir.path().join("space"),
            limits: Limits {
                max_outbound_messages: 1,
                ..Default::default()
            },
        };
        let mut messages = config
            .drain_for_testing_only(
                principal,
                baselines,
                queued,
                &mut engine,
                SpaceResources {
                    sequencer: &mut seq,
                    labels: &mut labels,
                    worlds: &mut worlds,
                    admission_work: Default::default(),
                },
            )?
            .into_iter();
        let initial = paint(&mut browser, messages.next().unwrap())?;
        assert!(initial.len() > 14);
        if dropped {
            // ListInsert on the first root, list zero, for each stored row.
            for id in [removed.id, row.id] {
                let insert = [
                    b"\x04\x00".as_slice(),
                    &1u32.to_le_bytes(),
                    &0u32.to_le_bytes(),
                    &id,
                ]
                .concat();
                assert!(
                    initial.windows(insert.len()).any(|w| w == insert),
                    "missing initial item"
                );
            }
        }
        assert!(paint(&mut browser, messages.next().unwrap())?.len() > 14);
        let mut offset = 0;
        if let RefusalCase::DroppedRemoval {
            refused_window: true,
        } = case
        {
            use commonfabric_core_server::protocol::{Refusal, RefusalMessage};
            let mut bytes = ServerMessage::Refusal(RefusalMessage {
                seq: 3,
                sub_id: 1,
                request_id: 9,
                reason: Refusal::Refused,
            })
            .encode()?;
            bytes[5] = 0x36; // The host marks a window refusal for the browser core.
            assert!(browser.deliver(&bytes).starts_with(b"CRAB\x01\x00"));
            assert!(browser.tick(&tick).starts_with(b"CRAB\x01\x00"));
            offset = 1;
        }
        let mut removal = messages.next().expect("missing removal");
        if resync {
            let ServerMessage::First(first) = &mut removal else {
                panic!("missing empty replacement: {removal:?}");
            };
            first.seq += offset;
            assert_eq!((first.sub_id, first.request_id), (1, 8));
            if dropped {
                // The WebSocket transport correlates a live replacement with
                // the last confirmed request.
                first.request_id = 7;
            }
        } else {
            assert!(
                matches!(&removal, ServerMessage::Frame(frame) if frame.deltas.len() == 1 && frame.deltas[0].sub_id == 1)
            );
        }
        let render = paint(&mut browser, removal)?;
        let mut replacement = messages.next().expect("missing sibling resync");
        let ServerMessage::First(first) = &mut replacement else {
            panic!("missing sibling resync");
        };
        first.seq += offset;
        assert_eq!(first.sub_id, 2);
        if dropped {
            // A different view cannot reuse the retired list's request ID.
            let mut wrong_view = first.clone();
            wrong_view.sub_id = 1;
            wrong_view.request_id = 7;
            let reply = browser.deliver(&ServerMessage::First(wrong_view).encode()?);
            assert!(reply.starts_with(b"CRAB\x01\x01"));
            first.request_id = 8;
        }
        paint(&mut browser, replacement)?;
        assert!(messages.next().is_none());
        (render, 5 + offset)
    };
    // The page counts the paints that start a view anew.
    let baseline = |read: &mut commonfabric_core_protocol::wire::Reader| {
        assert_eq!(read.byte().unwrap(), 13); // Baseline
    };
    let hole_update = |render: &[u8], anew: bool| {
        let mut read = commonfabric_core_protocol::wire::Reader::new(render).unwrap();
        assert_eq!(read.byte().unwrap(), 0);
        assert_eq!(read.u32().unwrap(), 0);
        assert_eq!(read.u32().unwrap(), 1 + u32::from(anew));
        assert_eq!(read.byte().unwrap(), 2); // SetHole
        assert_eq!(read.byte().unwrap(), 0); // Explicit instance
        let instance = read.u32().unwrap();
        assert_eq!(read.u32().unwrap(), 0);
        let value = read.scalar().unwrap();
        if anew {
            baseline(&mut read);
        }
        (instance, value)
    };
    use commonfabric_core_ir::function::Value as Scalar;
    let cleared = if dropped {
        // A same-view baseline keeps the original root. It must remove
        // both items even when the transport lost the first removal.
        let mut read = commonfabric_core_protocol::wire::Reader::new(&render).unwrap();
        assert_eq!(read.byte().unwrap(), 0);
        assert_eq!(read.u32().unwrap(), 0);
        assert_eq!(read.u32().unwrap(), 3);
        let mut keys = Vec::new();
        for _ in 0..2 {
            assert_eq!(read.byte().unwrap(), 6); // ListRemove
            assert_eq!(read.byte().unwrap(), 0); // Explicit instance
            assert_eq!(read.u32().unwrap(), 1);
            assert_eq!(read.u32().unwrap(), 0);
            keys.push(read.fixed::<32>().unwrap());
        }
        baseline(&mut read);
        keys.sort();
        let mut expected = [row.id, removed.id];
        expected.sort();
        assert_eq!(keys, expected);
        1
    } else {
        let (cleared, value) = hole_update(&render, resync);
        assert_eq!(value, Scalar::Unit);
        cleared
    };

    if projected {
        let mut restored = publish(
            &mut engine,
            &mut seq,
            &mut labels,
            &mut worlds,
            report.durable.batch + 2,
            Ok(Default::default()),
        )?;
        assert!(restored.disconnect.is_empty() && restored.refusals.is_empty());
        let frame = restored.frames.remove(&actor.id).unwrap();
        assert_eq!(frame.deltas.len(), 1);
        assert_eq!(frame.deltas[0].sub_id, 1);
        let render = advance(&mut browser, next_seq, frame)?;
        assert_eq!(hole_update(&render, false), (cleared, Scalar::Int(42)));
        return Ok(());
    }

    row.fields.insert(0, Value::Int(43));
    let (_, mut delivery) = engine.row_batch(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut worlds,
            admission_work: Default::default(),
        },
        vec![event(2)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            overlay.upserts.push((key, row.clone()));
            Ok(overlay)
        },
        Default::default(),
    )?;
    assert!(delivery.disconnect.is_empty());
    assert!(delivery.refusals.is_empty());
    let updates = &delivery.frames[&actor.id].deltas;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].sub_id, 2);
    let render = advance(
        &mut browser,
        next_seq,
        delivery.frames.remove(&actor.id).unwrap(),
    )?;
    let (updated, value) = hole_update(&render, false);
    assert_ne!(updated, cleared);
    assert_eq!(value, Scalar::Int(43));
    Ok(())
}

#[test]
fn t_view_28_home_wish_reads_the_pinned_export_and_loses_access_on_revoke() -> HostResult<()> {
    use commonfabric_core_server::exec_core::PublishedSpaceHead;
    let dir = tempfile::tempdir()?;
    let signer = SigningKey::from_seed(&[34; 32]);
    let principal = PrincipalId(signer.did().digest());
    let plan = producer_plan();
    let unrelated = RelationId(1);
    let mut db = Store::open(dir.path().join("home"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut home = SpaceEngine::new(install(dir.path(), &plan)?, vec![principal], seed)
        .with_space(principal.0);
    home.open(&mut db)?;
    let root = db.configured_instance(plan.header.lineage)?;
    let current = LabelStore::open(&db)?;
    assert!(home.designate(
        &mut db,
        &current,
        ActingSession {
            id: SessionId(1),
            principal
        },
        b"root",
        Some(root.as_bytes())
    )?);
    let reader = home.head_reader();
    let before = reader.load().unwrap();
    let consumer = wish_views(WishSource::Home);
    let input = InputId(9);
    let independent = ViewId(1);
    let verified = commonfabric_core_verify::verify_plan(&consumer).unwrap();
    let read = |head: &PublishedSpaceHead| read_count(head, principal, "count");
    assert_eq!(read(&before), Ok(commonfabric_core_exec::Value::Int(42)));
    let target = commonfabric_core_server::exec_core::Target::Wish {
        space: principal.0,
        instance: Some(*root.as_bytes()),
        name: "count".into(),
    };
    let local = tempfile::tempdir()?;
    let mut destination = Store::open(local.path().join("consumer"))?;
    destination.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let rows = [serde_json::json!({"relation":0,"fields":{"0":0}})];
    let mut client = SpaceEngine::new(
        install(local.path(), &consumer)?,
        vec![principal],
        serde_json::from_value(serde_json::json!({"rows":rows}))?,
    )
    .with_space([8; 32]);
    client.bind_deployment(&signer);
    client.mount_home(principal, reader.clone());
    client.open(&mut destination)?;
    let key = RelationKey {
        lineage: consumer.header.lineage,
        relation: REL,
    };
    let mut seed = destination.read(|s| s.scan_relation(key))?.pop().unwrap();
    destination.write(|writer| {
        for n in 1..50 {
            seed.id = [n; 32];
            seed.fields.insert(0, Value::Int(n.into()));
            writer.upsert(key, &seed)?;
        }
        Ok(())
    })?;
    {
        use commonfabric_core_ir::identity::Id;
        use commonfabric_core_server::exec_core::Target;
        use commonfabric_core_store::instances::{Binding, Instance, Link, Source};
        let child = Instance {
            id: Id::from_bytes([70; 32]),
            owner: Some(Id::from_bytes(seed.id)),
            plan: verified.hash(),
            lineage: consumer.header.lineage,
        };
        let binding = |n| Binding {
            source: Source::Reference(Link {
                instance: seed.owner,
                relation: REL.0,
                row: [n; 32],
                field: KEY.0,
                label: 0,
                supplier: 0,
                writable: false,
            }),
            fields: Default::default(),
            allow_skip: false,
        };
        destination.write(|w| w.create_instance(child, &[(input, binding(1))].into()))?;
        let loaded = client.load_instance(&destination, Some(child.id))?;
        assert!(Arc::ptr_eq(
            &loaded,
            &client.load_instance(&destination, Some(child.id))?
        ));
        assert_eq!(client.reference_count(&Target::Handle([1; 32])), 1);
        let commit = |client: &mut SpaceEngine, db: &mut Store, ingress| -> HostResult<()> {
            let mut labels = LabelStore::open(db)?;
            let mut seq = Sequencer::open(db, Default::default())?;
            let event = QueuedEvent {
                ingress,
                principal: principal.0,
                target: seed.owner.to_vec(),
                retry_key: None,
                plan_hash: verified.hash().0,
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 0,
                random_seed: [0; 32],
            };
            let (report, _) = client.row_batch(
                SpaceResources {
                    sequencer: &mut seq,
                    labels: &mut labels,
                    worlds: &mut Worlds::default(),
                    admission_work: Default::default(),
                },
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
                },
                commonfabric_core_store::sequencer::BatchOptions {
                    write_plane: Some(Box::new(|w, _| {
                        if ingress == 1 {
                            w.rebind(child.id, input, &binding(2))
                        } else {
                            w.remove_owned(child.owner.unwrap())
                        }
                    })),
                    ..Default::default()
                },
            )?;
            assert_eq!(report.accepted, 1);
            assert!(report.changed.is_empty());
            Ok(())
        };
        commit(&mut client, &mut destination, 1)?;
        assert_eq!(client.reference_count(&Target::Handle([1; 32])), 0);
        let next = client.load_instance(&destination, Some(child.id))?;
        assert_eq!(loaded.bindings[&input], binding(1));
        assert_eq!(next.bindings[&input], binding(2));
        assert_eq!(client.reference_count(&Target::Handle([1; 32])), 0);
        assert_eq!(client.reference_count(&Target::Handle([2; 32])), 1);
        commit(&mut client, &mut destination, 2)?;
        assert_eq!(client.reference_count(&Target::Handle([2; 32])), 0);
        assert!(client.load_instance(&destination, Some(child.id)).is_err());
        assert_eq!(client.reference_count(&Target::Handle([2; 32])), 0);
    }
    let actor = ActingSession {
        id: SessionId(3),
        principal,
    };
    let request = request(
        *destination
            .configured_instance(consumer.header.lineage)?
            .as_bytes(),
    );
    let mut local_labels = LabelStore::open(&destination)?;
    client.prepare_view(&mut destination, &local_labels, actor, &request)?;
    let other = ActingSession {
        id: SessionId(4),
        principal,
    };
    let mut other_request = request.clone();
    other_request.view = independent.0;
    other_request.sub_id = 2;
    client.prepare_view(&mut destination, &local_labels, actor, &other_request)?;
    client.prepare_view(&mut destination, &local_labels, other, &other_request)?;
    let mut local_seq = Sequencer::open(&mut destination, Default::default())?;
    let mut worlds = Worlds::default();
    assert!(matches!(
        client.subscribe(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds
            },
            actor,
            request
        )?,
        ViewReply::Delivery(_)
    ));
    assert!(matches!(
        client.subscribe(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds
            },
            actor,
            other_request.clone()
        )?,
        ViewReply::Delivery(_)
    ));
    assert!(matches!(
        client.subscribe(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds,
            },
            other,
            other_request
        )?,
        ViewReply::Delivery(_)
    ));
    assert_eq!(client.reference_count(&target), 1);
    assert!(
        client
            .source_changed(
                CoreRead {
                    sequencer: &local_seq,
                    labels: &mut local_labels,
                    worlds: &mut worlds
                },
                actor.id
            )?
            .frames
            .is_empty()
    );
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let mut row = db.read(|s| s.scan_relation(key))?.pop().unwrap();
    row.fields.insert(0, Value::Int(43));
    let reviewed = rmp_serde::to_vec(&(row.owner, row.id, &row.fields))?;
    let event = QueuedEvent {
        ingress: 1,
        principal: principal.0,
        target: row.owner.to_vec(),
        retry_key: None,
        plan_hash: executable_hash(&plan).unwrap().0,
        arguments: vec![],
        // A `COSE_Sign1` over the reviewed row, and then the signer's key.
        evidence: Some(commonfabric_core_identity::cose::evidence(
            &signer.try_sign_cose(&reviewed)?,
            signer.public_key(),
        )),
        admitted_at_ms: 0,
        random_seed: [0; 32],
    };
    let mut labels = LabelStore::open(&db)?;
    let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((key, row.clone()));
        Ok(overlay)
    };
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    let mut check = |event: &QueuedEvent, _: &OverlayView<'_>, overlay: &EventOverlay| {
        use commonfabric_core_store::log::RefusalReason;
        let (_, written) = &overlay.upserts[0];
        let payload = rmp_serde::to_vec(&(written.owner, written.id, &written.fields)).unwrap();
        let (signature, key) = event
            .evidence
            .as_deref()
            .and_then(commonfabric_core_identity::cose::read_evidence)
            .ok_or(RefusalReason::Fault)?;
        let payload = commonfabric_core_identity::cose::to_be_signed(&payload);
        commonfabric_core_identity::verify_signature(key, &payload, signature)
            .ok()
            .filter(|signer| signer.digest() == event.principal)
            .map(|_| ())
            .ok_or(RefusalReason::Fault)
    };
    let mut altered = event.clone();
    altered.evidence.as_mut().unwrap()[0] ^= 1;
    altered.ingress = 2;
    let (report, _) = home.row_batch(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut Worlds::default(),
            admission_work: Default::default(),
        },
        vec![event.clone(), altered],
        &mut run,
        commonfabric_core_store::sequencer::BatchOptions {
            check: Some(&mut check),
            ..Default::default()
        },
    )?;
    assert_eq!((report.accepted, report.refused), (1, 1));
    let delivery = client.source_changed(
        CoreRead {
            sequencer: &local_seq,
            labels: &mut local_labels,
            worlds: &mut worlds,
        },
        actor.id,
    )?;
    assert_eq!(delivery.frames[&actor.id].deltas.len(), 1);
    let name = Text::from("count");
    assert_eq!(
        reader.load().unwrap().export_revision(&name),
        Some(report.durable.batch)
    );
    assert!(before.export_revision(&name).unwrap() < report.durable.batch);
    assert_eq!(
        read(&reader.load().unwrap()),
        Ok(commonfabric_core_exec::Value::Int(43))
    );
    assert_eq!(read(&before), Ok(commonfabric_core_exec::Value::Int(42)));
    let published = report.durable.batch + 10;
    home.row_committed(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut Worlds::default(),
            admission_work: Default::default(),
        },
        &report,
        [(
            name.clone(),
            PublishedExport {
                export_rev: published,
                output: Ok(Default::default()),
            },
        )]
        .into(),
    )?;
    let mut report = report;
    for (ingress, relation) in [(3, unrelated), (4, REL)] {
        let mut update = row.clone();
        update.fields.insert(0, Value::Int(44));
        if relation == unrelated {
            update.id = [77; 32];
        }
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            overlay
                .upserts
                .push((RelationKey { relation, ..key }, update.clone()));
            Ok(overlay)
        };
        (report, _) = home.row_batch(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut Worlds::default(),
                admission_work: Default::default(),
            },
            vec![QueuedEvent {
                ingress,
                ..event.clone()
            }],
            &mut run,
            Default::default(),
        )?;
        let head = reader.load().unwrap();
        let rev = head.export_revision(&name).unwrap();
        let delivery = client.source_changed(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds,
            },
            actor.id,
        )?;
        assert!(delivery.disconnect.is_empty());
        if relation == unrelated {
            assert_eq!(rev, published);
            assert!(delivery.frames.is_empty());
        } else {
            assert!(rev > published);
            assert!(!head.exports.contains_key(&name));
            assert_eq!(read(&head), Ok(commonfabric_core_exec::Value::Int(44)));
            assert_eq!(delivery.frames[&actor.id].deltas.len(), 1);
        }
    }
    let refused = PublishedExport {
        export_rev: published + 2,
        output: Err(UnavailableReason::Refused),
    };
    home.row_committed(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut Worlds::default(),
            admission_work: Default::default(),
        },
        &report,
        [(name.clone(), refused.clone())].into(),
    )?;
    assert!(read(&reader.load().unwrap()).is_err());
    for subscriber in [actor, other] {
        let delivery = client.source_changed(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds,
            },
            subscriber.id,
        )?;
        assert!(delivery.disconnect.is_empty());
        if subscriber == actor {
            assert_subscription_end(&delivery, local_seq.durable().generation, actor.id, 1)?;
        } else {
            assert!(delivery.refusals.is_empty());
        }
    }
    assert_eq!(client.reference_count(&target), 0);
    seed.fields.insert(0, Value::Int(99));
    let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((key, seed.clone()));
        Ok(overlay)
    };
    let (_, delivery) = client.row_batch(
        SpaceResources {
            sequencer: &mut local_seq,
            labels: &mut local_labels,
            worlds: &mut worlds,
            admission_work: Default::default(),
        },
        vec![QueuedEvent {
            ingress: 3,
            plan_hash: verified.hash().0,
            target: seed.owner.to_vec(),
            ..event
        }],
        &mut run,
        Default::default(),
    )?;
    assert!(delivery.disconnect.is_empty());
    assert_eq!(delivery.frames[&other.id].deltas.len(), 1);
    let updates = &delivery.frames[&actor.id].deltas;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].sub_id, 2);
    assert!(
        home.row_committed(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut Worlds::default(),
                admission_work: Default::default()
            },
            &report,
            [(
                name,
                PublishedExport {
                    export_rev: 0,
                    ..refused
                }
            )]
            .into(),
        )
        .is_err()
    );
    let subject = Subject::Principal(principal);
    db.set_member(Subject::Principal(PrincipalId([9; 32])), Some(Role::Owner))?;
    db.set_member(subject, None)?;
    home.publish_authority(
        &db,
        &labels,
        &[subject, Subject::Principal(PrincipalId([9; 32]))],
    )?;
    let after = reader.load().unwrap();
    assert!(after.reader_fact(principal).is_none());
    assert!(read(&after).is_err());
    Ok(())
}

/// A producer keeps its own count of revisions. After a restart of the server
/// it can be lower than the batch that the image was loaded at.
#[test]
fn a_home_wish_follows_a_producer_whose_count_is_below_the_loaded_batch() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let signer = SigningKey::from_seed(&[34; 32]);
    let principal = PrincipalId(signer.did().digest());
    let actor = ActingSession {
        id: SessionId(3),
        principal,
    };
    let plan = producer_plan();
    let mut db = Store::open(dir.path().join("home"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let open = |db: &mut Store| -> HostResult<SpaceEngine> {
        let seed =
            serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
        let mut home = SpaceEngine::new(install(dir.path(), &plan)?, vec![principal], seed)
            .with_space(principal.0);
        home.open(db)?;
        Ok(home)
    };
    let mut home = open(&mut db)?;
    let root = db.configured_instance(plan.header.lineage)?;
    let mut labels = LabelStore::open(&db)?;
    assert!(home.designate(&mut db, &labels, actor, b"root", Some(root.as_bytes()))?);
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let mut row = db.read(|s| s.scan_relation(key))?.pop().unwrap();
    let mut write = |seq: &mut Sequencer, ingress| {
        row.fields.insert(0, Value::Int(ingress as i64));
        let event = QueuedEvent {
            ingress,
            principal: principal.0,
            target: row.owner.to_vec(),
            retry_key: None,
            plan_hash: executable_hash(&plan).unwrap().0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
        };
        seq.submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.upserts.push((key, row.clone()));
                Ok(overlay)
            },
            Default::default(),
        )
    };
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    for ingress in 1..=4 {
        write(&mut seq, ingress)?;
    }
    drop(seq);
    let mut home = open(&mut db)?;
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    assert!(seq.durable().batch > 2);

    let consumer = wish_views(WishSource::Home);
    let local = tempfile::tempdir()?;
    let mut destination = Store::open(local.path().join("consumer"))?;
    destination.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let seed = serde_json::json!({"rows":[{"relation":0,"fields":{"0":0}}]});
    let mut client = SpaceEngine::new(
        install(local.path(), &consumer)?,
        vec![principal],
        serde_json::from_value(seed)?,
    )
    .with_space([8; 32]);
    client.bind_deployment(&signer);
    client.mount_home(principal, home.head_reader());
    client.open(&mut destination)?;
    // The page shows as many rows as the wish says.
    let rows = RelationKey {
        lineage: consumer.header.lineage,
        relation: REL,
    };
    let mut shown = destination.read(|s| s.scan_relation(rows))?.pop().unwrap();
    destination.write(|writer| {
        for n in 1..10 {
            shown.id = [n; 32];
            writer.upsert(rows, &shown)?;
        }
        Ok(())
    })?;
    let page = destination.configured_instance(consumer.header.lineage)?;
    let request = request(*page.as_bytes());
    let mut local_labels = LabelStore::open(&destination)?;
    client.prepare_view(&mut destination, &local_labels, actor, &request)?;
    let local_seq = Sequencer::open(&mut destination, Default::default())?;
    let mut worlds = Worlds::default();
    assert!(matches!(
        client.subscribe(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds,
            },
            actor,
            request
        )?,
        ViewReply::Delivery(_)
    ));
    for export_rev in 1..=2 {
        let report = write(&mut seq, 4 + export_rev)?;
        let output = Ok(Default::default());
        home.row_committed(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut Worlds::default(),
                admission_work: Default::default(),
            },
            &report,
            [(Text::from("count"), PublishedExport { export_rev, output })].into(),
        )?;
        let delivery = client.source_changed(
            CoreRead {
                sequencer: &local_seq,
                labels: &mut local_labels,
                worlds: &mut worlds,
            },
            actor.id,
        )?;
        assert_eq!(delivery.frames[&actor.id].deltas.len(), 1);
    }
    Ok(())
}

#[test]
fn t_view_28_loaded_handle_leases_follow_committed_rows() -> HostResult<()> {
    use commonfabric_core_server::exec_core::Target;
    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    let links = RelationId(1);
    let mut def = plan.relations[&REL].clone();
    def.row_type = TypeId(plan.types.len() as u32);
    def.fields.get_mut(&KEY).unwrap().ty = field(REF);
    plan.types.push(TypeDef::Row {
        fields: [(KEY, field(REF))].into(),
    });
    plan.relations.insert(links, def);
    let hash = executable_hash(&plan).unwrap();
    let key = |relation| RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let actor = principal(3);
    let mut db = Store::open(dir.path().join("links"))?;
    db.set_member(Subject::Principal(actor), Some(Role::Owner))?;
    let mut engine = SpaceEngine::new(install(dir.path(), &plan)?, vec![actor], Default::default());
    engine.open(&mut db)?;
    let owner = *db.configured_instance(plan.header.lineage)?.as_bytes();
    let row = |id, value, visibility| Row {
        id: [id; 32],
        owner,
        partition: 0,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 1,
        occurrence: None,
        fields: [(0, value)].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility,
    };
    let visibility = |relation| {
        db.indexes(key(relation))
            .unwrap()
            .into_iter()
            .map(|i| (i, 0))
            .collect::<BTreeMap<_, _>>()
    };
    let bases = visibility(REL);
    let pointers = visibility(links);
    db.write(|w| {
        for id in [1, 2] {
            w.upsert(key(REL), &row(id, Value::Int(id.into()), bases.clone()))?;
            w.upsert(
                key(links),
                &row(id + 2, Value::Ref([1; 32]), pointers.clone()),
            )?;
        }
        Ok(())
    })?;
    engine.load_relations(&db, hash, [links].into())?;
    let first = Target::Handle([1; 32]);
    let next = Target::Handle([2; 32]);
    assert_eq!(engine.reference_count(&first), 2);
    assert_eq!(
        engine.take_dependency_changes(),
        [(first.clone(), true)].into()
    );
    let mut labels = LabelStore::open(&db)?;
    let mut seq = Sequencer::open(&mut db, Default::default())?;
    let mut worlds = Worlds::default();
    for ingress in 1..=2 {
        let event = QueuedEvent {
            ingress,
            principal: actor.0,
            target: owner.to_vec(),
            retry_key: None,
            plan_hash: hash.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
        };
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            if ingress == 1 {
                overlay
                    .upserts
                    .push((key(links), row(3, Value::Ref([2; 32]), pointers.clone())));
            } else {
                overlay.deletes.push((key(links), [4; 32]));
            }
            Ok(overlay)
        };
        engine.row_batch(
            SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut worlds,
                admission_work: Default::default(),
            },
            vec![event],
            &mut run,
            Default::default(),
        )?;
        let expected = if ingress == 1 {
            (next.clone(), true)
        } else {
            (first.clone(), false)
        };
        assert_eq!(engine.take_dependency_changes(), [expected].into());
    }
    assert_eq!(engine.reference_count(&first), 0);
    assert_eq!(engine.reference_count(&next), 1);
    Ok(())
}

#[test]
fn space_reader_browser_applies_first_window_and_resume_frames() -> HostResult<()> {
    use commonfabric_core_ir::plan::{ExchangeRule, ModulePolicy};
    use commonfabric_core_server::protocol::{FrameMessage, ServerMessage, WindowMessage};
    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let module = [6; 32];
    let policy = ModulePolicy {
        module,
        symbol: "space".into(),
        rules: vec![ExchangeRule {
            name: "read".into(),
            guard: ExchangeGuard::Reader {
                variable: "who".into(),
            },
        }],
    };
    let digest = policy.digest().unwrap();
    let atom = PolicyAtom {
        kind: atom_kind::MODULE_POLICY,
        parameters: vec![
            AtomParameter::Digest { bytes: module },
            AtomParameter::Text {
                value: policy.symbol.clone(),
            },
            AtomParameter::Digest { bytes: digest },
        ],
        guards: Default::default(),
        evidence: Default::default(),
    };
    plan.interface.module_policies.insert(digest, policy);
    plan.policies.insert(
        PolicyId(0),
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [atom].into(),
                }]
                .into(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .policies
        .declared_floor = Some(PolicyId(0));
    let actor = ActingSession {
        id: SessionId(1),
        principal: principal(1),
    };
    let mut store = Store::open(dir.path().join("reader"))?;
    store.set_member(Subject::Principal(principal(2)), Some(Role::Owner))?;
    store.set_member(Subject::Principal(actor.principal), Some(Role::Reader))?;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":7}}]}))?;
    let mut engine = SpaceEngine::new(install(dir.path(), &plan)?, vec![actor.principal], seed)
        .with_space([8; 32]);
    engine.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    engine.open(&mut store)?;
    let mut labels = LabelStore::open(&store)?;
    let mut worlds = Worlds::default();
    let mut req = request(*store.configured_instance(plan.header.lineage)?.as_bytes());
    req.include_changes = true;
    engine.prepare_view(&mut store, &labels, actor, &req)?;
    let mut seq = Sequencer::open(&mut store, Default::default())?;
    let ViewReply::Delivery(first) = engine.subscribe(
        CoreRead {
            sequencer: &seq,
            labels: &mut labels,
            worlds: &mut worlds,
        },
        actor,
        req.clone(),
    )?
    else {
        panic!("reader refused")
    };
    let changes =
        commonfabric_core_abi::decode_projection(&first.rows, false).ok_or("Invalid projection")?;
    let placed = changes
        .values()
        .flatten()
        .filter(|e| matches!(e, commonfabric_core_exec::client::views::Edit::Place { .. }))
        .count();
    assert_eq!(placed, 1);
    assert!(first.changes.is_some());
    // The policy of the plan names nobody. The delivery names this reader, whom
    // the rule of the policy admits, and hides the policy.
    assert!(first_drawing::redacts(
        &first.rows,
        &did(&actor.principal.0)
    ));
    let mut browser = commonfabric_core_abi::Core::default();
    let positions = first.positions;
    let message = ServerMessage::First(first);
    first_drawing::check(&message.encode()?);
    let reply = browser.deliver(&message.encode()?);
    assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
    assert_eq!(ServerMessage::decode(&message.encode()?)?, message);
    let ViewReply::Delivery(frame) = engine.window(
        CoreRead {
            sequencer: &seq,
            labels: &mut labels,
            worlds: &mut worlds,
        },
        actor,
        WindowMessage {
            sub_id: 1,
            request_id: 2,
            window: req.window,
        },
    )?
    else {
        panic!("window refused")
    };
    assert_eq!(frame.deltas.len(), 1);
    let message = ServerMessage::Frame(FrameMessage {
        seq: 2,
        dictionaries: frame.dictionaries,
        deltas: frame.deltas,
        ..Default::default()
    });
    let reply = browser.deliver(&message.encode()?);
    assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
    assert!(
        browser
            .tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat())
            .starts_with(b"CRAB\x01\x00")
    );
    assert_eq!(ServerMessage::decode(&message.encode()?)?, message);
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let mut row = seq.store().read(|s| s.scan_relation(key))?.pop().unwrap();
    row.fields.insert(0, Value::Int(8));
    let event = QueuedEvent {
        ingress: 1,
        principal: principal(2).0,
        target: row.owner.to_vec(),
        retry_key: None,
        plan_hash: executable_hash(&plan).unwrap().0,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 0,
        random_seed: [0; 32],
    };
    let (report, delivery) = engine.row_batch(
        SpaceResources {
            sequencer: &mut seq,
            labels: &mut labels,
            worlds: &mut worlds,
            admission_work: Default::default(),
        },
        vec![event],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
            result.upserts.push((key, row.clone()));
            Ok(result)
        },
        Default::default(),
    )?;
    assert_eq!(report.changed.len(), 1);
    assert!(delivery.disconnect.is_empty());
    let mut resumed = engine.resume(
        CoreRead {
            sequencer: &seq,
            labels: &mut labels,
            worlds: &mut worlds,
        },
        actor,
        1,
        positions,
        &[executable_hash(&plan).unwrap().0],
    )?;
    resumed.seq = 3;
    assert!(resumed.deltas[0].positions.space > positions.space);
    let bytes = ServerMessage::Frame(resumed).encode()?;
    assert!(browser.deliver(&bytes).starts_with(b"CRAB\x01\x00"));
    let render = browser.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
    assert!(render.starts_with(b"CRAB\x01\x00"));
    assert_eq!(&render[6..10], &[0; 4]);
    assert!(u32::from_le_bytes(render[10..14].try_into()?) > 0);
    Ok(())
}

#[test]
fn dropping_the_writer_retires_its_published_head() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("retired"))?;
    let owner = principal(1);
    store.set_member(Subject::Principal(owner), Some(Role::Owner))?;
    let mut engine = SpaceEngine::new(
        install(dir.path(), &fixture())?,
        vec![owner],
        Default::default(),
    );
    engine.open(&mut store)?;
    let reader = engine.head_reader();
    assert!(reader.load().unwrap().reader_fact(owner).is_some());
    drop(engine);
    assert!(reader.load().is_none());
    Ok(())
}

#[test]
fn stale_authority_after_revocation_blocks_publication_until_rebuilt() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("revoked"))?;
    let owner = principal(1);
    let viewer = principal(2);
    let subject = Subject::Principal(viewer);
    store.set_member(Subject::Principal(owner), Some(Role::Owner))?;
    store.set_member(subject, Some(Role::Reader))?;
    let plan = fixture();
    let mut engine = SpaceEngine::new(
        install(dir.path(), &plan)?,
        vec![owner, viewer],
        Default::default(),
    );
    engine.open(&mut store)?;
    let stale = LabelStore::open(&store)?;
    let mut current = LabelStore::open(&store)?;
    current.write(&mut store, |tx| {
        tx.record_policy(
            (plan.header.lineage, PolicyId(0)),
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        )
    })?;
    engine.publish_authority(&store, &current, &[])?;
    let reader = engine.head_reader();
    assert!(reader.load().unwrap().reader_fact(viewer).is_some());
    store.set_member(subject, None)?;
    assert!(
        engine
            .publish_authority(&store, &stale, &[subject])
            .is_err()
    );
    assert!(reader.load().is_none());
    engine.load_relations(&store, executable_hash(&plan).unwrap(), [REL].into())?;
    assert!(reader.load().is_none());
    engine.publish_authority(&store, &current, &[])?;
    assert!(reader.load().unwrap().reader_fact(viewer).is_none());
    Ok(())
}

/// A reader compares the cuts of two heads to know whether it saw one state of a space.
/// Loading a relation shows it nothing new. A role, a grant or another instance can
/// decide what it may read, also where the store has the change before the writer
/// publishes it.
#[test]
fn a_loaded_relation_keeps_the_cut_of_its_space() -> HostResult<()> {
    use commonfabric_core_store::labels::Grant;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("loaded"))?;
    let owner = principal(1);
    let viewer = Subject::Principal(principal(2));
    store.set_member(Subject::Principal(owner), Some(Role::Owner))?;
    let mut plan = fixture();
    // Each relation can be loaded once, and every step below loads one.
    let steps = [100, 101, 102, 103, 104, 105].map(RelationId);
    for relation in steps {
        let copy = plan.relations[&REL].clone();
        plan.relations.insert(relation, copy);
    }
    let hash = executable_hash(&plan).unwrap();
    let mut engine = SpaceEngine::new(install(dir.path(), &plan)?, vec![owner], Default::default());
    engine.open(&mut store)?;
    let mut labels = LabelStore::open(&store)?;
    let reader = engine.head_reader();
    let cut = || reader.load().unwrap().cut.clone();
    let [first, second, role, granted, revoked, bound] = steps;

    let opened = cut();
    for relation in [first, second] {
        engine.load_relations(&store, hash, [relation].into())?;
        let head = reader.load().unwrap();
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        assert!(head.root.relation(key).is_some());
        assert!(Arc::ptr_eq(&opened, &head.cut));
    }

    // Each change is in the store and not yet published when a relation is loaded.
    store.set_member(viewer, Some(Role::Reader))?;
    engine.load_relations(&store, hash, [role].into())?;
    let changed = cut();
    assert!(!Arc::ptr_eq(&opened, &changed));
    engine.publish_authority(&store, &labels, &[viewer])?;
    let published = cut();
    assert!(!Arc::ptr_eq(&changed, &published));

    labels.write(&mut store, |tx| {
        tx.record_grant(Grant {
            id: [1; 32],
            kind: "read".into(),
            resource: [8; 32],
            grantee: Atom::User("reader".into()),
            deadline: None,
        })
    })?;
    engine.load_relations(&store, hash, [granted].into())?;
    assert!(!Arc::ptr_eq(&published, &cut()));
    engine.publish_authority(&store, &labels, &[])?;
    let published = cut();
    labels.write(&mut store, |tx| tx.record_revocation([1; 32]))?;
    engine.load_relations(&store, hash, [revoked].into())?;
    assert!(!Arc::ptr_eq(&published, &cut()));
    engine.publish_authority(&store, &labels, &[])?;

    // An instance is unloaded before it is read with other bindings.
    let published = cut();
    engine.unload_instance(commonfabric_core_ir::identity::Id::from_bytes([7; 32]));
    engine.load_relations(&store, hash, [bound].into())?;
    assert!(!Arc::ptr_eq(&published, &cut()));
    Ok(())
}

fn compile(source: &str) -> Box<CompiledPlan> {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    compiled
}

/// Installs a compiled `Page` and binds its shared `inputs`.
fn page(
    dir: &std::path::Path,
    compiled: &CompiledPlan,
    inputs: &[&str],
) -> HostResult<(Arc<PlanAssets>, Bootstrap)> {
    let write = |hash: &[u8; 32], bytes: &[u8]| {
        let path = dir.join(format!("{}.plan", hex(hash)));
        std::fs::write(&path, bytes).map(|()| path)
    };
    let root = write(&compiled.plan_hash, &compiled.plan_bytes)?;
    let mut parts = vec![];
    for link in &compiled.links {
        parts.push(write(&link.plan_hash, &link.plan_bytes)?);
    }
    let lock = &compiled.updated_lock;
    let relation = lock.relations.active["entry#Page/PerSpace"];
    let bind = |&input: &&str| {
        let export = lock.exports.active[&format!("input:entry#Page.{input}")];
        [export, relation, lock.fields[&relation].active[input]]
    };
    let seed = Bootstrap {
        inputs: inputs.iter().map(bind).collect(),
        ..Default::default()
    };
    let assets = PlanAssets::with_libraries(&[root], &parts)?;
    Ok((Arc::new(assets), seed))
}

/// Two people may read the title, and only the other one the address.
const SHARED: &str = r#"
import {pattern,UI,type AnyOf,type Confidential,type Default,type PatternState} from "@commonfabric/pattern-language";
type User<S> = {type:"https://commonfabric.org/cfc/atom/User";subject:S};
type State = {
    title:Confidential<Default<string,"For two people">,readonly [AnyOf<readonly [User<"VIEWER">,User<"OTHER">]>]>;
    link:Confidential<Default<string,"https://example.org/hidden">,readonly [User<"OTHER">]>;
};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<p>{s.title}<a href={s.link}>Link</a></p>
}));
"#;

#[test]
fn the_browser_core_draws_a_partly_hidden_page_as_the_engine_does() -> HostResult<()> {
    use commonfabric_core_server::protocol::ServerMessage;

    let actor = ActingSession {
        id: SessionId(1),
        principal: principal(1),
    };
    let viewer = did(&actor.principal.0);
    let source = SHARED
        .replace("VIEWER", &viewer)
        .replace("OTHER", &did(&principal(2).0));
    let compiled = compile(&source);
    let dir = tempfile::tempdir()?;
    let mut db = Store::open(dir.path().join("space"))?;
    db.set_member(Subject::Principal(actor.principal), Some(Role::Owner))?;
    let (assets, seed) = page(dir.path(), &compiled, &["title", "link"])?;
    let mut engine = SpaceEngine::new(assets, vec![actor.principal], seed).with_space([8; 32]);
    engine.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    engine.open(&mut db)?;
    let lineage = decode_executable(&compiled.plan_bytes)?.header.lineage;
    let mut labels = LabelStore::open(&db)?;
    let request = SubscribeMessage {
        view: compiled.updated_lock.views.active["entry#Page.[UI]"],
        include_changes: true,
        ..request(*db.configured_instance(lineage)?.as_bytes())
    };
    engine.prepare_view(&mut db, &labels, actor, &request)?;
    let sequencer = Sequencer::open(&mut db, Default::default())?;
    let mut worlds = Worlds::default();
    let read = CoreRead {
        sequencer: &sequencer,
        labels: &mut labels,
        worlds: &mut worlds,
    };
    let ViewReply::Delivery(first) = engine.subscribe(read, actor, request)? else {
        panic!("expected a baseline")
    };
    assert!(first_drawing::redacts(&first.rows, &viewer));
    assert!(first_drawing::withholds_an_address(&first.rows));
    assert!(first.changes.is_some());
    first_drawing::check(&ServerMessage::First(first).encode()?);
    Ok(())
}

/// The root of the space offers a motto, and a part of its page looks it up.
const MOTTO: &str = r#"
import {pattern,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
const Motto = pattern((s:PatternState<{motto?:Wish<string,"space","motto">}>)=>({
    [UI]:<p>{s.motto ?? "no motto"}</p>
}));
export const Page = pattern((s:PatternState<{line:Default<string,"Festina lente">}>)=>({
    motto:s.line, [UI]:<main><b>Motto</b><Motto/></main>
}));
"#;

#[test]
fn a_refused_export_empties_only_the_part_that_looks_it_up() -> HostResult<()> {
    use commonfabric_core_server::protocol::{FrameMessage, ServerMessage};

    let compiled = compile(MOTTO);
    let lock = &compiled.updated_lock;
    let dir = tempfile::tempdir()?;
    let principal = principal(1);
    let actor = ActingSession {
        id: SessionId(1),
        principal,
    };
    let mut db = Store::open(dir.path().join("space"))?;
    db.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let (assets, seed) = page(dir.path(), &compiled, &["line"])?;
    let mut engine = SpaceEngine::new(assets, vec![principal], seed).with_space([8; 32]);
    engine.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    engine.open(&mut db)?;
    let lineage = decode_executable(&compiled.plan_bytes)?.header.lineage;
    let instance = db.configured_instance(lineage)?;
    let mut labels = LabelStore::open(&db)?;
    assert!(engine.designate(&mut db, &labels, actor, b"root", Some(instance.as_bytes()))?);
    let request = SubscribeMessage {
        view: lock.views.active["entry#Page.[UI]"],
        ..request(*instance.as_bytes())
    };
    engine.prepare_view(&mut db, &labels, actor, &request)?;
    let mut sequencer = Sequencer::open(&mut db, Default::default())?;
    let mut worlds = Worlds::default();
    let read = CoreRead {
        sequencer: &sequencer,
        labels: &mut labels,
        worlds: &mut worlds,
    };
    let ViewReply::Delivery(first) = engine.subscribe(read, actor, request)? else {
        panic!("expected a baseline")
    };

    let mut browser = commonfabric_core_abi::Core::default();
    let mut paint = |message: ServerMessage| -> HostResult<Vec<u8>> {
        let reply = browser.deliver(&message.encode()?);
        assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
        let render = browser.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
        assert!(render.starts_with(b"CRAB\x01\x00"), "{render:?}");
        Ok(render)
    };
    let shows = |render: &[u8]| {
        let text: Vec<_> = "Festina lente"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        render.windows(text.len()).any(|part| part == text)
    };
    assert!(shows(&paint(ServerMessage::First(first))?));
    let report = commonfabric_core_store::sequencer::BatchReport {
        durable: sequencer.durable().clone(),
        ..Default::default()
    };
    // The page stays open, and its part fills again when the export returns.
    for (seq, output) in [
        (2, Err(UnavailableReason::Refused)),
        (3, Ok(Default::default())),
    ] {
        let offered = output.is_ok();
        let export_rev = report.durable.batch + seq;
        let mut delivery = engine.row_committed(
            SpaceResources {
                sequencer: &mut sequencer,
                labels: &mut labels,
                worlds: &mut worlds,
                admission_work: Default::default(),
            },
            &report,
            [(Text::from("motto"), PublishedExport { export_rev, output })].into(),
        )?;
        assert!(delivery.disconnect.is_empty() && delivery.refusals.is_empty());
        let frame = delivery.frames.remove(&actor.id).unwrap();
        let render = paint(ServerMessage::Frame(FrameMessage {
            seq,
            dictionaries: frame.dictionaries,
            deltas: frame.deltas,
            ..Default::default()
        }))?;
        assert_eq!(shows(&render), offered);
    }
    Ok(())
}
