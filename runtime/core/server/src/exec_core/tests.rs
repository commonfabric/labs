//! Exercises the verified catalog and the server's lazy promotion boundary.

use super::{fixture, fixture::*, *};
use crate::protocol::ViewWindow as WireWindow;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::Window;

fn write(dir: &std::path::Path, plan: &ExecutablePlan) -> PlanHash {
    let hash = executable_hash(plan).unwrap();
    let path = dir.join(format!("{}.plan", crate::auth::hex(&hash.0)));
    std::fs::write(path, encode_executable(plan).unwrap()).unwrap();
    hash
}

#[test]
fn standalone_projection_requires_the_deployment_key_and_matches_a_verified_session() {
    use commonfabric_core_abi::session::{ClientKind, Open};
    let host = SigningKey::from_seed(&[99; 32]);
    let viewer = SigningKey::from_seed(&[1; 32]);
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(viewer.did().digest()),
    };
    let mut core = ExecSpaceCore::new(
        Default::default(),
        vec![actor.principal],
        Default::default(),
    );
    let project = |core: &ExecSpaceCore| -> HostResult<Label> {
        let expose = core
            .bindings
            .roots
            .projection(actor, viewer.did().as_str())?;
        Ok(expose(&private(&did(&[2; 32]))))
    };
    assert!(project(&core).is_err());
    core.bind_deployment(&host);
    let standalone = project(&core).unwrap();
    assert!(matches!(
        standalone.confidentiality[0][0],
        Atom::Redacted { .. }
    ));
    core.route_roots([7; 32], Default::default(), Default::default());
    assert!(project(&core).is_err());
    let open = Open {
        kind: ClientKind::Row,
        understands: vec![],
        requires: vec![],
        client_nonce: [1; 16],
        signing_key: viewer.did().to_string(),
        signature: viewer.try_sign(b"challenge").unwrap().to_vec(),
        chain: vec![],
        scope: None,
        client: None,
    };
    let verified =
        crate::lifecycle::chain::verify_open(&host, &open, b"challenge", None, 1).unwrap();
    core.authorities().insert(actor.id, verified);
    assert_eq!(project(&core).unwrap(), standalone);
}

#[test]
fn opens_metadata_and_keeps_indexed_windows_out_of_the_relation_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let unused = RelationId(57);
    let mut extra = plan.relations[&REL].clone();
    extra.row_type = TypeId(plan.types.len() as u32);
    plan.types.push(plan.types[ROW.0 as usize].clone());
    plan.relations.insert(unused, extra);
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
    let hash = write(dir.path(), &plan);
    let plans = Arc::new(PlanAssets::catalog(dir.path(), hash, &[]).unwrap());
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(
            crate::auth::random_key()
                .unwrap()
                .verifying_key()
                .to_bytes(),
        ),
    };
    let seed = serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}},{"relation":57,"fields":{"0":12}}]})).unwrap();
    let mut core = ExecSpaceCore::new(plans, vec![actor.principal], seed);
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor.principal),
            Some(Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let unloaded = |core: &ExecSpaceCore| {
        for r in [REL, unused] {
            assert!(
                core.image
                    .as_ref()
                    .unwrap()
                    .sequenced()
                    .relation(key(&plan, r))
                    .is_none()
            );
        }
    };
    unloaded(&core);
    let request = scan_request(store.configured_instance(plan.header.lineage).unwrap());
    let mut labels = LabelStore::open(&store).unwrap();
    core.prepare_view(&mut store, &labels, actor, &request)
        .unwrap();
    unloaded(&core);
    let sequencer = Sequencer::open(&mut store, Default::default()).unwrap();
    let read = CoreRead {
        worlds: &mut Default::default(),
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let ViewReply::Delivery(first) = core.subscribe(read, actor, request).unwrap() else {
        panic!("Missing indexed delivery")
    };
    assert!(first.rows.len() > 4);
    unloaded(&core);
}

#[test]
fn catalog_follows_mounted_hashes_and_child_interfaces_without_extra_roots() {
    let dir = tempfile::tempdir().unwrap();
    let interface = InterfaceId(13);
    let contract = MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        queries: Default::default(),
        verbs: Default::default(),
        allow_skip: false,
    };
    let mut provider = fixture();
    provider
        .interface
        .provides
        .insert(interface, contract.clone());
    let grandchild = write(dir.path(), &provider);
    let mut child = fixture();
    child.interface.requires.insert(interface, contract);
    let site = SubPlanUseId(4);
    child.sub_plans.insert(
        site,
        SubPlanUse {
            site: SiteId([13; 32]),
            target: SubPlanTarget::Reference { interface },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let library = write(dir.path(), &child);
    let mut root = fixture();
    root.sub_plans.insert(
        site,
        SubPlanUse {
            site: SiteId([17; 32]),
            target: SubPlanTarget::Plan { hash: library },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let template = root.templates.get_mut(&TemplateId(0)).unwrap();
    template.root = TemplateNode::Fragment {
        children: vec![
            template.root.clone(),
            TemplateNode::Application {
                sub_plan: site,
                bindings: Default::default(),
            },
        ],
    };
    let hash = write(dir.path(), &root);
    let assets = PlanAssets::catalog(dir.path(), hash, &[grandchild]).unwrap();
    assert_eq!(
        assets.roots().map(|(&id, _)| id).collect::<Vec<_>>(),
        vec![hash]
    );
    let demand = Demand::new(
        &assets,
        &root,
        BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: hash,
            view: VIEW,
            params: vec![],
            window: Default::default(),
        },
        &BrowserPolicy::default(),
    )
    .unwrap();
    assert_eq!(demand.children, BTreeSet::from([library, grandchild]));
    let path = dir
        .path()
        .join(format!("{}.plan", crate::auth::hex(&grandchild.0)));
    std::fs::write(path, encode_executable(&root).unwrap()).unwrap();
    assert!(PlanAssets::catalog(dir.path(), hash, &[grandchild]).is_err());
}

#[test]
fn integrity_floors_preserve_each_required_atom() {
    let term = |kind| IntegrityExpr::Atom {
        atom: PolicyAtom {
            kind,
            parameters: vec![AtomParameter::Context {
                value: ContextValue::Principal,
            }],
            guards: Default::default(),
            evidence: Default::default(),
        },
    };
    let terms = vec![
        term(atom_kind::AUTHORED_BY),
        term(atom_kind::REPRESENTS_PRINCIPAL),
    ];
    assert_eq!(
        integrity_floor(
            &IntegrityExpr::All {
                terms: terms.clone()
            },
            "viewer"
        )
        .unwrap(),
        vec![
            IntegrityPattern::AuthoredBy {
                sender: Some("viewer".into()),
                message_id: None
            },
            IntegrityPattern::RepresentsPrincipal {
                subject: "viewer".into()
            }
        ]
    );
    let wrapped = |term| IntegrityExpr::Any {
        terms: vec![IntegrityExpr::All { terms: vec![term] }],
    };
    for term in &terms {
        assert_eq!(
            integrity_floor(&wrapped(term.clone()), "viewer").unwrap(),
            integrity_floor(term, "viewer").unwrap()
        );
    }
    let conjunction = IntegrityExpr::All {
        terms: terms.iter().cloned().map(wrapped).collect(),
    };
    assert_eq!(
        integrity_floor(&wrapped(conjunction), "viewer").unwrap(),
        integrity_floor(
            &IntegrityExpr::All {
                terms: terms.clone()
            },
            "viewer"
        )
        .unwrap()
    );
    assert!(integrity_floor(&wrapped(IntegrityExpr::None), "viewer").is_err());
    assert!(integrity_floor(&wrapped(IntegrityExpr::Any { terms }), "viewer").is_err());
    assert!(integrity_floor(&IntegrityExpr::All { terms: vec![] }, "viewer").is_err());
    assert!(integrity_floor(&IntegrityExpr::Any { terms: vec![] }, "viewer").is_err());
}

#[test]
fn certification_floors_require_one_named_policy() {
    let certified = |parameters| IntegrityExpr::Atom {
        atom: PolicyAtom {
            kind: commonfabric_core_compiler::POLICY_CERTIFIED,
            parameters,
            guards: Default::default(),
            evidence: Default::default(),
        },
    };
    let policy = AtomParameter::Text {
        value: "review".into(),
    };
    assert_eq!(
        integrity_floor(&certified(vec![policy.clone()]), "viewer").unwrap(),
        vec![IntegrityPattern::PolicyCertified {
            policy_id: Some("review".into()),
            enforcer: None,
        }]
    );
    for invalid in [
        vec![],
        vec![AtomParameter::Text { value: "".into() }],
        vec![AtomParameter::Principal {
            value: "review".into(),
        }],
        vec![policy.clone(), policy],
    ] {
        assert!(integrity_floor(&certified(invalid), "viewer").is_err());
    }
}

pub(super) fn scan_request(instance: Id) -> SubscribeMessage {
    SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: vec![1; 32],
        instance: instance.as_bytes().to_vec(),
        view: VIEW.0,
        parameters: vec![],
        window: WireWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    }
}

fn external_text_plan() -> ExecutablePlan {
    let mut plan = fixture();
    let text = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::String);
    let mut column = plan.relations[&REL].fields[&KEY].clone();
    column.ty = field(text);
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .insert(FieldId(1), column);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FieldId(1), field(text));
    scan_template(&mut plan, REL, ROW)
        .arguments
        .insert(FieldId(1), EventArgument::Column { field: FieldId(1) });
    plan
}

#[test]
fn cold_bound_input_and_first_event_charge_external_reads_to_the_store() -> HostResult<()> {
    use crate::{
        protocol::ClientMessage,
        queue::{Running, SpaceConfig},
    };
    use commonfabric_core_store::members::Subject;
    for bound in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut plan = external_text_plan();
        let mut seed: Bootstrap = serde_json::from_value(serde_json::json!({
            "rows":[{"relation":0,"fields":{"0":42,"1":"x".repeat(8192)}}]
        }))?;
        if bound {
            plan.inputs.insert(
                InputId(0),
                InputDef {
                    ty: plan.relations[&REL].fields[&FieldId(1)].ty.ty,
                    kind: InputKind::Value,
                    default: None,
                    requires_integrity: None,
                    wish: None,
                    scope: None,
                },
            );
            seed.inputs.push([0, REL.0, 1]);
        }
        let hash = write(dir.path(), &plan);
        let plans = Arc::new(PlanAssets::catalog(dir.path(), hash, &[])?);
        let actor = ActingSession {
            id: SessionId(1),
            principal: PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest()),
        };
        let config = SpaceConfig {
            id: vec![1; 32],
            database: dir.path().join("db"),
            limits: Default::default(),
        };
        let mut core = ExecSpaceCore::new(plans, vec![actor.principal], seed);
        core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
        let mut store = Store::open(&config.database)?;
        store.set_member(Subject::Principal(actor.principal), Some(Role::Owner))?;
        let queue = config.queue(true)?;
        let running = Running::from_store(store, &config, &mut core, &queue, None)?;
        let (mut store, _paused) = running.pause()?;
        let instance = store.configured_instance(plan.header.lineage)?;
        let labels = LabelStore::open(&store)?;
        let batch = if bound {
            None
        } else {
            let (session, _output) = queue.connect(actor.principal, actor.principal).unwrap();
            let event = EventMessage {
                space: config.id.clone(),
                instance: instance.as_bytes().to_vec(),
                handler: HANDLER.0,
                owning_row: None,
                plan: Some(hash.0),
                arguments: commonfabric_core_abi::space::arguments(
                    &[
                        (0, call::Value::Int(7)),
                        (1, call::Value::text(&"new".into())),
                    ]
                    .into(),
                )
                .unwrap(),
                client_event_id: vec![9; 32],
                created_at_ms: crate::lifecycle::now() as f64,
                evidence: None,
                dependencies: vec![],
                session_values: vec![],
            };
            queue.request(session, ClientMessage::Event(event), 1)?;
            Some(queue.take_step().unwrap().batch().unwrap())
        };
        store.take_work();
        let before = binding::thread_io();
        if let Some(batch) = batch {
            core.bindings
                .prepare_events(core.image.as_mut().unwrap(), &store, &batch.events)?;
        } else {
            core.prepare_view(&mut store, &labels, actor, &scan_request(instance))?;
        }
        let verified = core.assets.root(hash).unwrap().installed.verified();
        let policy = core.bindings.policy(&plan, &labels, actor, 0)?;
        let mut worlds = Worlds::default();
        let image = core.image.as_ref().unwrap();
        let projection = worlds.project(
            &verified,
            actor.principal,
            &policy,
            &labels,
            image.sequenced(),
            None,
        )?;
        assert_eq!(projection.world.rows.len(), 1);
        let work = store.take_work();
        let after = binding::thread_io();
        assert_eq!(work.rows_decoded, 1);
        assert!(work.bytes_read >= 2 * 8192, "{work:?}");
        assert_eq!(
            work.bytes_read,
            after.bytes_read - before.bytes_read,
            "bound={bound} {work:?}"
        );
        assert!(image.accounting().blob_cache_bytes() >= 8192);
    }
    Ok(())
}

#[test]
fn cold_scan_and_installed_image_deliver_the_same_rows() {
    check_cold_scan(external_text_plan(), 0);
}

#[test]
fn cold_projection_drops_expired_external_values_between_batches() {
    check_expired_batches(external_text_plan());
}

#[test]
fn cold_projection_drops_expired_external_values_before_the_target_header() {
    let mut plan = external_text_plan();
    let mut source = fixture();
    let mut target = source.relations.remove(&REL).unwrap();
    target.row_type = TypeId(plan.types.len() as u32);
    plan.types.push(source.types[ROW.0 as usize].clone());
    let reference = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::RowRef {
            row_type: target.row_type,
        },
    });
    plan.relations.insert(RelationId(1), target);
    let mut column = plan.relations[&REL].fields[&KEY].clone();
    column.ty = field(reference);
    column.ty.optional = true;
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FieldId(2), column.ty.clone());
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .insert(FieldId(2), column);
    check_expired_batches(plan);
}

fn check_expired_batches(plan: ExecutablePlan) {
    let counts = check_cold_scan(plan, 1025);
    assert!(counts.len() > 1);
    assert_eq!(counts.iter().sum::<usize>(), 1025);
    assert!(
        counts[..counts.len() - 1].iter().all(|&n| n > 0),
        "{counts:?}"
    );
}

fn check_cold_scan(plan: ExecutablePlan, expired: usize) -> Vec<usize> {
    let dir = tempfile::tempdir().unwrap();
    let hash = write(dir.path(), &plan);
    let plans = Arc::new(PlanAssets::catalog(dir.path(), hash, &[]).unwrap());
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(
            crate::auth::random_key()
                .unwrap()
                .verifying_key()
                .to_bytes(),
        ),
    };
    let mut core = ExecSpaceCore::new(plans, vec![actor.principal], Default::default());
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor.principal),
            Some(Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let relation = key(&plan, REL);
    let indexes = store.indexes(relation).unwrap();
    store
        .write(|w| {
            for id in [1, 2] {
                let mut row = empty([id; 32], actor.principal.0, 0, &indexes);
                row.version = 1;
                row.fields.insert(0, Stored::Int(42));
                row.fields.insert(1, Stored::Text(vec![b'a' + id; 8192]));
                w.upsert(relation, &row)?;
            }
            Ok(())
        })
        .unwrap();
    for start in (0..expired).step_by(128) {
        store
            .write(|w| {
                for i in start..(start + 128).min(expired) {
                    let mut id = [0; 32];
                    id[24..].copy_from_slice(&(i as u64).to_be_bytes());
                    let mut row = empty(id, actor.principal.0, 0, &indexes);
                    row.version = 1;
                    row.expiry = Some(commonfabric_core_store::TimestampSecs(1));
                    row.fields.insert(0, Stored::Int(42));
                    row.fields.insert(1, Stored::Text(vec![b'x'; 8192]));
                    w.upsert(relation, &row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    let mut labels = LabelStore::open(&store).unwrap();
    let mut subscribe = |sub_id| {
        let mut request = scan_request(store.configured_instance(plan.header.lineage).unwrap());
        request.sub_id = sub_id;
        core.prepare_view(&mut store, &labels, actor, &request)
            .unwrap();
        let sequencer = Sequencer::open(&mut store, Default::default()).unwrap();
        // Rebuild from the installed image on the second read.
        let read = CoreRead {
            worlds: &mut Worlds::default(),
            sequencer: &sequencer,
            labels: &mut labels,
        };
        sequencer.store().take_work();
        let before = binding::thread_io();
        let ViewReply::Delivery(first) = core.subscribe(read, actor, request).unwrap() else {
            panic!("Missing delivery")
        };
        if sub_id == 1 {
            let work = sequencer.store().take_work();
            let after = binding::thread_io();
            assert_eq!(work.rows_decoded, 2 + expired as u64);
            assert!(work.bytes_read >= 2 * 8192, "{work:?}");
            assert_eq!(work.bytes_read, after.bytes_read - before.bytes_read);
            assert_eq!(after.opens, before.opens);
            assert_eq!(
                core.image.as_ref().unwrap().accounting().blob_cache_bytes(),
                0
            );
        }
        first.rows
    };
    world::EXPIRED_PER_BATCH.take();
    let cold = subscribe(1);
    let counts = world::EXPIRED_PER_BATCH.take();
    assert!(cold.len() > 4);
    assert_eq!(cold, subscribe(2));
    counts
}

#[test]
fn presence_updates_follow_demand_and_policy_positions_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let hash = write(dir.path(), &plan);
    let plans = Arc::new(PlanAssets::catalog(dir.path(), hash, &[]).unwrap());
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest()),
    };
    let mut core = ExecSpaceCore::new(plans, vec![actor.principal], Default::default());
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor.principal),
            Some(Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let request = scan_request(store.configured_instance(plan.header.lineage).unwrap());
    core.prepare_view(&mut store, &labels, actor, &request)
        .unwrap();
    let sequencer = Sequencer::open(&mut store, Default::default()).unwrap();
    let mut position = labels.position();
    let mut last = None;
    let mut update = |core: &mut ExecSpaceCore, pos| {
        core.presence_updates(actor, [1; 32], Role::Owner, pos, &mut last)
    };
    assert!(update(&mut core, position).is_none());
    let mut worlds = Worlds::default();
    macro_rules! read {
        () => {
            CoreRead {
                worlds: &mut worlds,
                sequencer: &sequencer,
                labels: &mut labels,
            }
        };
    }
    assert!(matches!(
        core.subscribe(read!(), actor, request).unwrap(),
        ViewReply::Delivery(_)
    ));
    assert!(update(&mut core, position).is_some());
    assert!(update(&mut core, position).is_none());
    let request = WindowMessage {
        sub_id: 1,
        request_id: 2,
        window: WireWindow {
            cursor: vec![],
            count: 5,
        },
    };
    assert!(matches!(
        core.window(read!(), actor, request).unwrap(),
        ViewReply::Delivery(_)
    ));
    assert!(update(&mut core, position).is_some());
    assert!(update(&mut core, position).is_none());
    position.policy += 1;
    assert!(update(&mut core, position).unwrap().is_empty());
    assert!(update(&mut core, position).is_none());
    position.grants += 1;
    assert!(update(&mut core, position).unwrap().is_empty());
    assert!(update(&mut core, position).is_none());
    core.unsubscribe(read!(), actor, 1);
    assert!(update(&mut core, position).unwrap().is_empty());
    assert!(update(&mut core, position).is_none());
}

#[path = "../../tests/support/nested.rs"]
mod nested;

#[test]
fn bootstrap_excludes_the_smaller_list_item_view() {
    assert_eq!(crate::http::root_view(&nested::plan()), Some(ViewId(99)));
}

#[test]
fn only_imports_share_the_stateful_roots_lineage() {
    let dir = tempfile::tempdir().unwrap();
    let child = fixture();
    let hash = write(dir.path(), &child);
    let mut root = fixture();
    root.sub_plans.insert(
        SubPlanUseId(1),
        SubPlanUse {
            site: SiteId([13; 32]),
            target: SubPlanTarget::Plan { hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let path = |hash: PlanHash| {
        dir.path()
            .join(format!("{}.plan", crate::auth::hex(&hash.0)))
    };
    let parent = write(dir.path(), &root);
    let linked = PlanAssets::with_libraries(&[path(parent)], &[path(hash)]).unwrap();
    assert_eq!(
        linked
            .installed_plans()
            .map(|(&id, _)| id)
            .collect::<Vec<_>>(),
        [parent]
    );
    assert!(linked.installed_plan(hash).is_none());
    let mut other = child.clone();
    other.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Int { value: 42 },
    };
    let paths = [path(hash), path(write(dir.path(), &other))];
    let assets = Arc::new(PlanAssets::load(&paths).unwrap());
    let mut core = ExecSpaceCore::new(assets, vec![], Bootstrap::default());
    let mut store = Store::open(dir.path().join("db")).unwrap();
    assert_eq!(
        core.open(&mut store).unwrap_err().to_string(),
        "Conflicting instance lineages"
    );
    assert!(store.retained_plans().unwrap().is_empty());
}

#[test]
fn a_list_can_render_its_own_view_with_a_separate_item_template() {
    let mut plan = nested::plan();
    plan.views.remove(&ViewId(1));
    plan.templates.get_mut(&TemplateId(0)).unwrap().view = ViewId(99);
    let TemplateNode::Fragment { children } =
        &mut plan.templates.get_mut(&TemplateId(1)).unwrap().root
    else {
        unreachable!()
    };
    let TemplateNode::List { view, .. } = &mut children[0] else {
        unreachable!()
    };
    *view = ViewId(99);
    assert_eq!(crate::http::root_view(&plan), Some(ViewId(99)));
}

#[test]
fn retained_plans_require_the_current_root_and_all_stored_imports() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("with-child")).unwrap();
    let child = fixture();
    let child_hash = executable_hash(&child).unwrap();
    let mut parent = fixture();
    parent.header.lineage = LineageId([42; 32]);
    parent.sub_plans.insert(
        SubPlanUseId(4),
        SubPlanUse {
            site: SiteId([17; 32]),
            target: SubPlanTarget::Plan { hash: child_hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let root = executable_hash(&parent).unwrap();
    store.install_plan(&child).unwrap();
    store.install_plan(&parent).unwrap();
    let mut cache = None;
    let initial = PlanAssets::load_retained(&store, root, &mut cache).unwrap();
    let again = PlanAssets::load_retained(&store, root, &mut cache).unwrap();
    assert!(Arc::ptr_eq(&initial, &again));
    let mut missing = Store::open(dir.path().join("missing-child")).unwrap();
    missing.install_plan(&parent).unwrap();
    assert!(PlanAssets::load_retained(&missing, root, &mut cache).is_err());
    let other = PlanAssets::load_retained(&store, child_hash, &mut cache).unwrap();
    assert!(other.root(child_hash).is_some());
    assert!(!other.entries.contains_key(&root));
}

#[test]
fn plan_assets_install_allows_active_followed_plan_and_refuses_replacement() {
    use commonfabric_core_store::space::follow::{Mode, Origin, Settings, Target};

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("followed-root")).unwrap();
    let plan = fixture();
    let hash = executable_hash(&plan).unwrap();
    store.install_plan(&plan).unwrap();
    store
        .write(|writer| {
            writer.record_follow(
                Origin {
                    owner: PrincipalId([1; 32]),
                    delegate: None,
                    position: 0,
                    recorded_at_ms: 0,
                },
                Target {
                    lineage: plan.header.lineage.0,
                    source_space: [2; 32],
                    publisher: PrincipalId([3; 32]),
                },
                Settings {
                    mode: Mode::Auto,
                    hold_ms: 0,
                    keeps_source: true,
                },
            )
        })
        .unwrap();
    let active_assets = PlanAssets::from_store(&store, hash).unwrap();
    active_assets.install(&mut store).unwrap();

    let mut replacement = plan;
    replacement.types.push(replacement.types[0].clone());
    let replacement_hash = write(dir.path(), &replacement);
    let replacement_assets = PlanAssets::catalog(dir.path(), replacement_hash, &[]).unwrap();
    let error = replacement_assets.install(&mut store).unwrap_err();
    assert!(
        error.to_string().contains("Cannot save a followed lineage"),
        "unexpected error: {error}"
    );
}

#[test]
fn topics_board_and_detail_use_declared_indexes() {
    check_topics_views(None);
}

#[test]
fn a_false_capture_predicate_skips_the_lookup_build() {
    check_topics_views(Some(
        r#"// @jsxImportSource @commonfabric/pattern-language
import { pattern, type Default, type PatternState, type PerSpace, type PerSession, UI } from "@commonfabric/pattern-language";
interface Board {
  topics: PerSpace<Default<{number:number}[], []>>;
  selected: PerSession<Default<number, 0>>;
  needle: PerSession<Default<string, "">>;
}
export const Topics = pattern((state: PatternState<Board>) => {
  const { topics, selected, needle } = state;
  return {
    [UI]: <section>{topics.filter((_row) => selected === 0 && needle.trim() === "")
      .slice(0, 1).map(topic => <div>{topic.number}</div>)}</section>
  };
});"#,
    ));
}

fn check_topics_views(guard: Option<&str>) {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: if let Some(source) = guard {
            [("main.tsx".into(), source.into())].into()
        } else {
            ["main.tsx", "board.ts", "time.ts"]
                .map(|name| {
                    (
                        name.into(),
                        std::fs::read_to_string(format!(
                            "{}/../../../base/pattern-language/topics/{name}",
                            env!("CARGO_MANIFEST_DIR")
                        ))
                        .unwrap(),
                    )
                })
                .into()
        },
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
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    use commonfabric_core_exec::{
        Datum, RowKey, World,
        eval::{EvalCounters, indexed},
    };
    use commonfabric_core_kernel::LabelDictionary;
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let relation = RelationId(lock.relations.active["entry#Topics.topics"]);
    let field = |name: &str| FieldId(lock.fields[&relation.0].active[name]);
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("db")).unwrap();
    store.install_plan(&plan).unwrap();
    let key = key(&plan, relation);
    let indexes = store.indexes(key).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let datum = |value| Datum::new(value, public.clone());
    let number = |n: u32| datum(Value::Number(Number::new(f64::from(n))));
    let mut world = World::default();
    world.existence.insert(relation, public.clone());
    for &id in plan.relations[&relation].fields.keys() {
        world.field_labels.insert((relation, id), public.clone());
    }
    let text = datum(Value::Text("alpha".into()));
    let filed = datum(Value::Record(
        [
            (0, text.clone()),
            (1, number(1)),
            (2, datum(Value::Principal("reader".into()))),
        ]
        .into(),
    ));
    for start in (1..=10_000_u32).step_by(250) {
        store
            .write(|writer| {
                for n in start..start + 250 {
                    let mut id = [0; 32];
                    id[..4].copy_from_slice(&n.to_be_bytes());
                    let mut row = empty(id, [0; 32], 0, &indexes);
                    row.occurrence = Some(u64::from(n).to_be_bytes().to_vec());
                    let fields = if guard.is_some() {
                        BTreeMap::from([(field("number"), number(n))])
                    } else {
                        BTreeMap::from([
                            (field("number"), number(n)),
                            (field("lastActivityAt"), number(n / 3)),
                            (field("commentCount"), number(0)),
                            (field("body"), text.clone()),
                            (field("title"), text.clone()),
                            (field("filed"), filed.clone()),
                        ])
                    };
                    for (column, value) in &fields {
                        row.fields.insert(
                            column.0,
                            client::encode_field(
                                &plan,
                                plan.relations[&relation].fields[column].ty.ty,
                                value,
                            )
                            .unwrap(),
                        );
                    }
                    writer.upsert(key, &row)?;
                    let row_key = RowKey {
                        relation,
                        id: Id::from_bytes(id),
                    };
                    world
                        .row_order
                        .insert(row_key.clone(), (u64::from(n), public.clone()));
                    world.rows.insert(
                        row_key,
                        commonfabric_core_exec::Row {
                            fields,
                            existence: public.clone(),
                        },
                    );
                }
                Ok(())
            })
            .unwrap();
    }
    let bytes = world.projection_bytes();
    assert!(bytes <= 16 * 1024 * 1024, "{bytes}");
    let first = baseline(&plan);
    let (session, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let cases: &[(&str, u32, usize)] = if guard.is_some() {
        &[("0", 1, 0)]
    } else {
        &[
            ("0/0", 50, 50),
            ("0/1", 50, 50),
            ("2", 9876, 1),
            ("2", 10001, 0),
        ]
    };
    for &(path, bound, expected) in cases {
        let view = ViewId(lock.views.active[&format!("entry#Topics.[UI]/list/{path}")]);
        let query = plan.views[&view].query;
        assert_eq!(
            plan.interface.index_reads.contains_key(&query),
            guard.is_none(),
            "{path}"
        );
        for (i, p) in plan.queries[&query].parameters.iter().enumerate() {
            if matches!(plan.types[p.ty.0 as usize], TypeDef::Number) {
                world.query_parameters.insert(
                    (query, p.id),
                    number(if i == 0 || guard.is_some() { bound } else { 0 }),
                );
            } else if guard.is_some() {
                world.query_parameters.insert((query, p.id), text.clone());
            }
        }
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut counts = EvalCounters::default();
        store.take_work();
        let output = store
            .read(|snapshot| {
                Ok(evaluator.read_view(
                    view,
                    &[],
                    Some(indexed::Access {
                        source: indexed::Source::Sqlite(snapshot, key),
                        classes: &[(0, public.clone())].into(),
                    }),
                    &mut labels,
                    16_777_216,
                    &mut counts,
                ))
            })
            .unwrap()
            .unwrap();
        assert_eq!(store.take_work().rows_decoded, 0);
        assert_eq!(output.rows.len(), expected);
        assert_eq!(counts.rows_scanned, 0);
        assert_eq!(
            counts.index_rows,
            if guard.is_some() {
                0
            } else {
                expected.max(1) as u64
            }
        );
        let reference = evaluator
            .query(
                query,
                &[],
                &mut labels,
                16_777_216,
                &mut EvalCounters::default(),
            )
            .unwrap();
        let tight = store
            .read(|snapshot| {
                Ok(evaluator.read_view(
                    view,
                    &[],
                    Some(indexed::Access {
                        source: indexed::Source::Sqlite(snapshot, key),
                        classes: &[(0, public.clone())].into(),
                    }),
                    &mut labels,
                    1000,
                    &mut EvalCounters::default(),
                ))
            })
            .unwrap();
        let full = evaluator.query(query, &[], &mut labels, 1000, &mut EvalCounters::default());
        assert!(matches!(full, Err(commonfabric_core_exec::Refusal::Limit)));
        assert_eq!(tight.err(), full.err(), "{path}");
        assert_eq!(output.existence, reference.existence);
        assert_eq!(output.rows.len(), reference.rows.len());
        for (actual, full) in output.rows.iter().zip(reference.rows) {
            assert_eq!(actual.id, full.id);
            assert_eq!(actual.record, full.record);
        }
    }

    // A private row outside the visible window (or a rejected predicate)
    // still contributes to strict membership. Neither path may omit it.
    let mut id = [0; 32];
    id[..4].copy_from_slice(&5000_u32.to_be_bytes());
    let mut hidden = store.read(|s| s.get(key, &id)).unwrap().unwrap();
    hidden.labels.existence = 1;
    hidden.visibility.values_mut().for_each(|v| *v = 1);
    store.write(|w| w.upsert(key, &hidden)).unwrap();
    let restricted = labels.intern(private("other")).unwrap();
    world
        .rows
        .get_mut(&RowKey {
            relation,
            id: Id::from_bytes(id),
        })
        .unwrap()
        .existence = restricted.clone();
    let classes = [(0, public), (1, restricted)].into();
    let view = ViewId(lock.views.active[&format!("entry#Topics.[UI]/list/{}", cases[0].0)]);
    let result = store
        .read(|snapshot| {
            Ok(Evaluator::new(
                &verified,
                &world,
                &session,
                &identity,
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .read_view(
                view,
                &[],
                Some(indexed::Access {
                    source: indexed::Source::Sqlite(snapshot, key),
                    classes: &classes,
                }),
                &mut labels,
                16_777_216,
                &mut EvalCounters::default(),
            ))
        })
        .unwrap();
    assert!(matches!(
        result,
        Err(commonfabric_core_exec::Refusal::Refused)
    ));
}

#[test]
fn mounted_predicate_observes_a_row_forwarded_by_leave() {
    use commonfabric_core_exec::{
        Datum, Reference, RowKey, World,
        eval::{EvalCounters, indexed},
    };
    use commonfabric_core_kernel::LabelDictionary;
    let mut plan = fixture();
    let boolean = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bool);
    let signature = TypeId(plan.types.len() as u32);
    let parameters = vec![REF, REF];
    plan.types.push(TypeDef::Signature {
        parameters: parameters.clone(),
        result: boolean,
    });
    let condition = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: boolean,
        value: Literal::Bool { value: true },
    });
    let leave = Box::new(Arm {
        arguments: vec![ValueId(1)],
        body: Block {
            parameters: vec![REF],
            result: Some(REF),
            instructions: vec![],
            exit: Exit::Branch {
                target: Branch {
                    depth: 0,
                    kind: BranchKind::Leave,
                    arguments: vec![ValueId(0)],
                },
            },
        },
    });
    let function = FunctionId(plan.functions.len() as u32);
    plan.functions.push(Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![],
        calls: Default::default(),
        effects: Default::default(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters,
            result: None,
            instructions: vec![
                instruction(
                    Some(boolean),
                    Operation::Constant {
                        constant: condition,
                    },
                ),
                instruction(
                    Some(REF),
                    Operation::If {
                        condition: ValueId(2),
                        yes: leave.clone(),
                        no: leave,
                    },
                ),
                instruction(
                    Some(boolean),
                    Operation::RefEq {
                        left: ValueId(3),
                        right: ValueId(0),
                    },
                ),
            ],
            exit: Exit::Return {
                value: Some(ValueId(4)),
            },
        },
    });
    let query = QueryId(1);
    let edge = |i| QueryEdge {
        node: NodeId(i),
        row_type: REF,
    };
    plan.queries.insert(
        query,
        QueryDef {
            nodes: vec![
                QueryNode {
                    row_type: REF,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: REF,
                    operator: Operator::Project {
                        from: edge(0),
                        function,
                        sources: vec![],
                        arguments: vec![QueryArgument::Parameter { id: ParameterId(0) }],
                        filter: true,
                        first: false,
                    },
                },
            ],
            output: edge(1),
            ..point_query()
        },
    );
    let branch_view = ViewId(1);
    let mut view = plan.views[&VIEW].clone();
    view.template = None;
    view.query = query;
    view.row_type = REF;
    plan.views.insert(branch_view, view);
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("branch")).unwrap();
    store.install_plan(&plan).unwrap();
    let relation = key(&plan, REL);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut world = World::default();
    world.existence.insert(REL, public.clone());
    world.field_labels.insert((REL, KEY), public.clone());
    let target = RowKey {
        relation: REL,
        id: Id::from_bytes([7; 32]),
    };
    let mut row = empty([7; 32], [0; 32], 0, &store.indexes(relation).unwrap());
    row.fields.insert(KEY.0, Stored::Int(1));
    store.write(|w| w.upsert(relation, &row)).unwrap();
    world.rows.insert(
        target.clone(),
        commonfabric_core_exec::Row {
            existence: public.clone(),
            fields: [(KEY, Datum::new(Value::Int(1), public.clone()))].into(),
        },
    );
    let first = baseline(&plan);
    let (session, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let identity = SpaceIdentity::new(&[9; 32]);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let evaluator = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let args = [Datum::new(
        Value::Reference(Reference::Row(target)),
        labels.intern(private("reader")).unwrap(),
    )];
    let full = evaluator
        .query(
            query,
            &args,
            &mut labels,
            10000,
            &mut EvalCounters::default(),
        )
        .unwrap();
    assert_eq!(full.rows.len(), 1);
    let mounted = store
        .read(|snapshot| {
            Ok(evaluator.read_view(
                branch_view,
                &args,
                Some(indexed::Access {
                    source: indexed::Source::Sqlite(snapshot, relation),
                    classes: &[(0, public.clone())].into(),
                }),
                &mut labels,
                10000,
                &mut EvalCounters::default(),
            ))
        })
        .unwrap()
        .unwrap();
    assert_eq!(mounted.existence, full.existence);
    assert_eq!(mounted.rows.len(), 1);
    assert_eq!(mounted.rows[0].record, full.rows[0].record);
}
