//! Exercises the verified catalog and the server's lazy promotion boundary.

use super::{fixture, fixture::*, *};
use crate::protocol::ViewWindow as WireWindow;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{Window, WishSpec};

fn write(dir: &std::path::Path, plan: &ExecutablePlan) -> PlanHash {
    let hash = executable_hash(plan).unwrap();
    let path = dir.join(format!("{}.plan", crate::auth::hex(&hash.0)));
    std::fs::write(path, encode_executable(plan).unwrap()).unwrap();
    hash
}

#[test]
fn waiting_columns_reserve_room_across_spaces_until_their_calls_end() {
    use commonfabric_core_store::{instances::Labeled, schema::Value};
    use std::sync::Mutex;

    let sessions = columns::Sessions::default();
    let connection = Arc::new(Mutex::new(columns::SessionValues::default()));
    let write = |space| {
        let field = FieldUse {
            relation: RelationId(1),
            field: FieldId(1),
        };
        let key = ([space; 32], [2; 32], PlanHash([3; 32]), [4; 32], field);
        let value = Labeled {
            value: Value::Bytes(vec![0; 600_000]),
            label: 0,
        };
        columns::SessionValues {
            columns: [(key, value)].into(),
            ..Default::default()
        }
    };
    let first = write(1);
    let second = write(2);
    assert!(sessions.fits(&connection, [&first], true));
    let pending = Arc::new(Mutex::new(first));
    sessions.wait(&connection, 1, &pending);
    assert!(!sessions.fits(&connection, [&second], true));
    assert!(!sessions.fits(&connection, [&second], false));
    // Two writes to the same field can never take up two places.
    assert!(sessions.fits(&connection, [&write(1)], true));
    drop(pending);
    assert!(sessions.fits(&connection, [&second], true));
}

/// A press can call a verb here and another space. What the verb left waits for the
/// answer, and a later press that answers first decides the field.
#[test]
fn fields_that_wait_for_a_call_lose_to_a_later_edit() {
    use commonfabric_core_store::schema::Value;
    use std::sync::Mutex;

    let sessions = columns::Sessions::default();
    let connection = Arc::new(Mutex::new(columns::SessionValues::default()));
    let mount = ([1; 32], [2; 32], PlanHash([3; 32]));
    let used = |field| FieldUse {
        relation: RelationId(1),
        field: FieldId(field),
    };
    let write = |fields: &[u32], text: u8| {
        let fields = fields.iter().map(|&field| {
            let value = commonfabric_core_exec::client::views::Field {
                wrapped: false,
                reason: None,
                value: Some(Value::Bytes(vec![text])),
                labels: Default::default(),
                references: Default::default(),
            };
            (used(field), value)
        });
        columns::SessionValues {
            fields: [(mount, fields.collect())].into(),
            ..Default::default()
        }
    };
    let waiting = [(4, write(&[1, 2], 4)), (5, write(&[2, 3], 5))];
    let waiting = waiting.map(|(call, values)| {
        let values = Arc::new(Mutex::new(values));
        sessions.wait(&connection, call, &values);
        (call, values)
    });
    sessions.install(&connection, write(&[1], 9));
    // The later call answers first.
    for (call, values) in waiting.iter().rev() {
        let values = std::mem::take(&mut *values.lock().unwrap());
        sessions.apply(&connection, values, Some(*call));
    }
    let held = connection.lock().unwrap();
    let text = |field| held.fields[&mount][&used(field)].value.clone();
    for (field, left) in [(1, 9), (2, 5), (3, 5)] {
        assert_eq!(text(field), Some(Value::Bytes(vec![left])), "{field}");
    }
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
        keys: vec![],
        signing_key: viewer.public_key().to_vec(),
        signature: viewer.try_sign1(b"challenge").unwrap(),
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

/// A root whose part applies the provider of a contract.
struct NestedProvider {
    root: ExecutablePlan,
    hash: PlanHash,
    library: PlanHash,
    grandchild: PlanHash,
}

impl NestedProvider {
    fn write(dir: &std::path::Path, mut provider: ExecutablePlan) -> Self {
        let interface = InterfaceId(13);
        let contract = MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        };
        provider
            .interface
            .provides
            .insert(interface, contract.clone());
        let grandchild = write(dir, &provider);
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
        let library = write(dir, &child);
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
        let hash = write(dir, &root);
        Self {
            root,
            hash,
            library,
            grandchild,
        }
    }

    fn catalog(&self, dir: &std::path::Path) -> HostResult<PlanAssets> {
        PlanAssets::catalog(dir, self.hash, &[self.grandchild])
    }

    fn demand(&self, assets: &PlanAssets) -> Demand {
        let subscription = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: self.hash,
            view: VIEW,
            params: vec![],
            window: Default::default(),
        };
        let policy = BrowserPolicy::default();
        Demand::new(assets, &self.root, subscription, &policy, false, false).unwrap()
    }
}

#[test]
fn catalog_follows_mounted_hashes_and_child_interfaces_without_extra_roots() {
    let dir = tempfile::tempdir().unwrap();
    let nested = NestedProvider::write(dir.path(), fixture());
    let assets = nested.catalog(dir.path()).unwrap();
    assert_eq!(
        assets.roots().map(|(&id, _)| id).collect::<Vec<_>>(),
        vec![nested.hash]
    );
    assert_eq!(
        nested.demand(&assets).children,
        BTreeSet::from([nested.library, nested.grandchild])
    );
    let path = dir
        .path()
        .join(format!("{}.plan", crate::auth::hex(&nested.grandchild.0)));
    std::fs::write(path, encode_executable(&nested.root).unwrap()).unwrap();
    assert!(nested.catalog(dir.path()).is_err());
}

#[test]
fn the_server_composes_a_page_whose_part_applies_a_provider_with_a_lookup() {
    for looks_up in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut provider = fixture();
        if looks_up {
            let wish = WishSpec {
                source: WishSource::Home,
                name: "count".into(),
            };
            provider.inputs.insert(
                InputId(40),
                InputDef {
                    ty: INT,
                    kind: InputKind::Value,
                    default: None,
                    requires_integrity: None,
                    wish: Some(wish),
                    scope: None,
                },
            );
        }
        let nested = NestedProvider::write(dir.path(), provider);
        let assets = nested.catalog(dir.path()).unwrap();
        assert_eq!(nested.demand(&assets).project_children, looks_up);
    }
}

/// A press that scans the list supplying a card's values needs the
/// server's window. A button that only receives a verb can stay local.
#[test]
fn a_card_scanning_its_own_list_keeps_the_mounted_window() {
    for (source, mounted) in [
        (
            include_str!("../../../../shell/test/reused-parts.fixture.tsx"),
            true,
        ),
        (
            include_str!("../../../../shell/test/child-verb.fixture.tsx"),
            false,
        ),
    ] {
        let compiled = compile(source);
        let page = decode_executable(&compiled.plan_bytes).unwrap();
        let [part] = compiled.links.as_slice() else {
            panic!("Expected one embedded pattern");
        };
        let child = decode_executable(&part.plan_bytes).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&child).unwrap();
        assert_eq!(
            demand::needs_mounted_window(&PlanAssets::default(), &page, &verified),
            mounted
        );
    }
}

#[test]
fn a_chosen_pattern_can_share_a_server_mount_with_a_tab_field() {
    let source = r#"
import {pattern,handler,UI,type JSX,type PatternRef,type PatternState,type Default,type PerUser,type PerSession} from "@commonfabric/pattern-language";
const Side = pattern((s:PatternState<{own?:PerUser<number>}>)=>({[UI]:<span>{s.own}</span>}));
interface Count { n:Default<number,0> }
const bump=handler<void,Count>((_,s)=>{s.n+=1;});
const Card=pattern((s:PatternState<Count>)=>({[UI]:<button onClick={bump(s)}>{s.n}</button>}));
type Choice=PatternRef<{},{[UI]:JSX.Element}>;
interface Page { items:Default<{kind:Choice}[],[]> }
const add=handler<void,Page>((_,s)=>{s.items.push({kind:Card.bind({})});});
export default pattern((s:PatternState<Page>)=>({
    [UI]:<div><Side/><button onClick={add(s)}>Add</button>{s.items.map(item=><item.kind/>)}</div>
}));
"#;
    for (field, mounted) in [
        ("own?:PerUser<number>", false),
        ("own:PerSession<Default<number,0>>", true),
    ] {
        let compiled = compile(&source.replace("own?:PerUser<number>", field));
        let dir = tempfile::tempdir().unwrap();
        for link in &compiled.links {
            write(dir.path(), &decode_executable(&link.plan_bytes).unwrap());
        }
        let page = decode_executable(&compiled.plan_bytes).unwrap();
        let hash = write(dir.path(), &page);
        let assets = PlanAssets::catalog(dir.path(), hash, &[]).unwrap();
        assert_eq!(demand::passes_storage(&assets, [&page]), mounted, "{field}");
    }
}

/// A handler can make instances of a pattern that keeps fields. The page shows
/// them through references, and they are no parts of it. So they do not decide
/// whether the server composes the page, and it still follows what they look up.
#[test]
fn a_pattern_that_only_a_handler_makes_is_no_part_of_the_page() {
    const PAGE: &str = r#"
import {pattern,handler,UI,type Default,type InstanceRef,type PatternState,type PerSession,type Wish} from "@commonfabric/pattern-language";
interface Shown {title:string}
interface Marks {marks:Default<number,0>;WISH}
const Form = pattern((s:PatternState<{text:PerSession<Default<string,"">>}>)=>({[UI]:<i>{s.text}</i>}));
export const Extra = pattern((s:PatternState<{more:Default<number,0>}>)=>({title:"Extra",[UI]:<p>{s.more}</p>}));
const copy = handler<void,{marks:number}>(()=>{const extra:InstanceRef<Shown>=Extra({});});
export const Note = pattern((s:PatternState<Marks>)=>({title:"Note",COPY[UI]:<p>{s.marks}INNER</p>}));
interface State {title:Default<string,"Notes">;notes:Default<{note:InstanceRef<Shown>}[],[]>}
const make = handler<void,State>((_,s)=>{const note:InstanceRef<Shown>=Note({});s.notes.push({note});});
const begin = handler<void,{title:string}>(()=>{const note:InstanceRef<Shown>=Note({});});
const Maker = pattern((s:PatternState<{title:string}>)=>({[UI]:<button onClick={begin(s)}>{s.title}</button>}));
const Page = pattern((s:PatternState<State>)=>({MAKE[UI]:<div>OUTER{s.notes.map(({note})=><section>{note}</section>)}</div>}));
export default Page;
"#;
    let part = ("OUTER", "<Maker title={s.title}/>");
    let composed = |parts: &[(&str, &str)]| {
        let mut source = PAGE.to_owned();
        for name in ["OUTER", "INNER", "WISH", "MAKE", "COPY"] {
            let part = parts.iter().find(|(n, _)| *n == name);
            source = source.replace(name, part.map_or("", |(_, code)| code));
        }
        let compiled = compile(&source);
        let dir = tempfile::tempdir().unwrap();
        for link in &compiled.links {
            write(dir.path(), &decode_executable(&link.plan_bytes).unwrap());
        }
        let page = decode_executable(&compiled.plan_bytes).unwrap();
        let hash = write(dir.path(), &page);
        let assets = PlanAssets::catalog(dir.path(), hash, &[]).unwrap();
        if parts == [part] {
            // The mounted Maker can draw without the plan of the Note it makes.
            let mut drawn = assets.part_hashes([hash]).unwrap();
            drawn.remove(&hash);
            let maker = drawn.pop_first().unwrap();
            assert!(drawn.is_empty());
            let maker = assets.entries[&maker].installed.verified();
            assert!(!demand::needs_mounted_window(
                &PlanAssets::default(),
                &page,
                &maker,
            ));
        }
        let subscription = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: hash,
            view: ViewId(compiled.updated_lock.views.active["entry#Page.[UI]"]),
            params: vec![],
            window: Default::default(),
        };
        let policy = BrowserPolicy::default();
        let demand = Demand::new(&assets, &page, subscription, &policy, false, false).unwrap();
        let asset = &assets.entries[&hash];
        assert!(asset.parts.lookups.is_empty());
        (demand.project_children, asset.wishes().count())
    };
    // The handler that makes them is in the page, in a part of the page, or in
    // an instance that the page shows.
    let page = ("MAKE", "make:make(s),");
    let shown = ("COPY", "copy:copy(s),");
    for parts in [&[page][..], &[part], &[shown], &[page, part, shown]] {
        assert_eq!(composed(parts), (true, 0), "{parts:?}");
    }
    // What they show can have a part with a field, and they can have a wish.
    let form = ("INNER", "<Form/>");
    let wish = ("WISH", r#"name?:Wish<string,"space","name">"#);
    for made_in in [page, part] {
        assert_eq!(composed(&[made_in, form]), (true, 0), "{made_in:?}");
        assert_eq!(composed(&[made_in, wish]), (true, 1), "{made_in:?}");
    }
    // Only the browser has what a part of the page keeps.
    assert_eq!(composed(&[page, ("OUTER", "<Form/>")]), (false, 0));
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
        session_values: vec![],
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
        let (mut store, _paused) = running.pause();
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
                statement: vec![],
            };
            queue.request(session, ClientMessage::Event(event), 1)?;
            Some(queue.take_step().unwrap().batch().unwrap())
        };
        store.take_work();
        let before = binding::thread_io();
        if let Some(batch) = batch {
            core.bindings.prepare_events(
                core.image.as_mut().unwrap(),
                &store,
                &Worlds::default(),
                &batch.events,
            )?;
        } else {
            core.prepare_view(&mut store, &labels, actor, &scan_request(instance))?;
        }
        let verified = core.assets.root(hash).unwrap().installed.verified();
        let policy = core
            .bindings
            .policy(*instance.as_bytes(), &plan, &labels, actor, 0, None)?;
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
    check_cold_scan(external_text_plan(), 0, false);
}

#[test]
fn scoped_projection_reuses_only_visible_blobs_without_opening_another_reader() {
    check_cold_scan(external_text_plan(), 0, true);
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
    let counts = check_cold_scan(plan, 1025, false);
    assert!(counts.len() > 1);
    assert_eq!(counts.iter().sum::<usize>(), 1025);
    assert!(
        counts[..counts.len() - 1].iter().all(|&n| n > 0),
        "{counts:?}"
    );
}

fn check_cold_scan(plan: ExecutablePlan, expired: usize, scoped: bool) -> Vec<usize> {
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
    let instance = store.configured_instance(plan.header.lineage).unwrap();
    let sibling = [3; 32];
    if scoped {
        let state = core
            .bindings
            .installations
            .get_mut(instance.as_bytes())
            .unwrap();
        Arc::make_mut(&mut state.selection).excluded.insert(sibling);
    }
    let relation = key(&plan, REL);
    let indexes = store.indexes(relation).unwrap();
    store
        .write(|w| {
            for id in [1, 2] {
                let owner = if scoped && id == 2 {
                    sibling
                } else {
                    actor.principal.0
                };
                let mut row = empty([id; 32], owner, 0, &indexes);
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
        let mut request = scan_request(instance);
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
                if scoped { 8192 } else { 0 }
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

fn prepared_scan(
    dir: &std::path::Path,
) -> (
    ExecSpaceCore,
    Store,
    LabelStore,
    ActingSession,
    SubscribeMessage,
) {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    prepared_plan(dir, &plan)
}

fn prepared_plan(
    dir: &std::path::Path,
    plan: &ExecutablePlan,
) -> (
    ExecSpaceCore,
    Store,
    LabelStore,
    ActingSession,
    SubscribeMessage,
) {
    prepared_view(dir, plan, VIEW.0)
}

pub(super) fn prepared_view(
    dir: &std::path::Path,
    plan: &ExecutablePlan,
    view: u32,
) -> (
    ExecSpaceCore,
    Store,
    LabelStore,
    ActingSession,
    SubscribeMessage,
) {
    let hash = write(dir, plan);
    let plans = Arc::new(PlanAssets::catalog(dir, hash, &[]).unwrap());
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest()),
    };
    let mut core = ExecSpaceCore::new(plans, vec![actor.principal], Default::default());
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let mut store = Store::open(dir.join("db")).unwrap();
    store
        .set_member(
            commonfabric_core_store::members::Subject::Principal(actor.principal),
            Some(Role::Owner),
        )
        .unwrap();
    core.open(&mut store).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let mut request = scan_request(store.configured_instance(plan.header.lineage).unwrap());
    request.view = view;
    core.prepare_view(&mut store, &labels, actor, &request)
        .unwrap();
    (core, store, labels, actor, request)
}

#[test]
fn a_directory_scan_activates_only_its_owner_and_reloads_after_a_write() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, mut request) = prepared_scan(dir.path());
    request.window.count = 50;
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let hash = store
        .read(|s| s.instance(Id::from_bytes(instance)))?
        .unwrap()
        .plan;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        hash,
    ));
    let relation = key(&fixture(), REL);
    let indexes = store.indexes(relation)?;
    let write = |store: &mut Store, id, owner| -> HostResult<()> {
        let mut row = empty([id; 32], owner, 0, &indexes);
        row.version = 1;
        row.fields.insert(KEY.0, Stored::Int(i64::from(id)));
        store.write(|w| w.upsert(relation, &row))?;
        Ok(())
    };
    for id in 10..50 {
        write(&mut store, id, instance)?;
    }
    write(&mut store, 2, [3; 32])?;
    let mut worlds = Worlds::default();
    let count = |core: &ExecSpaceCore| {
        core.bindings.peers[&actor.id].recipient.views(1).unwrap()[&(VIEW, 0)]
            .rows
            .len()
    };
    {
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        sequencer.store().take_work();
        let read = CoreRead {
            worlds: &mut worlds,
            sequencer: &sequencer,
            labels: &mut labels,
        };
        assert!(matches!(
            core.subscribe(read, actor, request)?,
            ViewReply::Delivery(_)
        ));
        assert_eq!(count(&core), 40);
        let work = sequencer.store().take_work();
        // The reference projection can read the rows a second time.
        // Neither projection needs a separate scan for the IDs.
        assert!(work.rows_decoded >= 40, "{work:?}");
        assert!(work.rows_read < work.rows_decoded + 40, "{work:?}");
        assert!(
            core.image
                .as_ref()
                .unwrap()
                .sequenced()
                .relation(relation)
                .is_none()
        );
    }
    write(&mut store, 4, instance)?;
    let changed = [(relation, [4; 32])];
    worlds.mark_changed(changed.iter().copied());
    let head = core.image.as_ref().unwrap().sequenced().positions();
    let mut report = BatchReport::default();
    report.durable.generation = head.generation;
    report.durable.batch = head.batch + 1;
    // The image stays at its batch, so the page takes a new copy.
    worlds.committed(&report);
    core.bindings.revisions.insert(relation, 1);
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let frame = core.bindings.refresh(
        actor.id,
        &sequencer,
        &mut labels,
        policy_time(&sequencer)?,
        None,
        vec![],
        &changed,
        &mut worlds,
        &mut BatchDelivery::default(),
    )?;
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(count(&core), 41);
    Ok(())
}

#[test]
fn a_directory_row_can_reference_a_target_in_a_later_batch() -> HostResult<()> {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let link = FieldId(2);
    let mut column = plan.relations[&REL].fields[&KEY].clone();
    column.ty = field(REF);
    column.ty.optional = true;
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(link, column.ty.clone());
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .insert(link, column);

    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_plan(dir.path(), &plan);
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        executable_hash(&plan).unwrap(),
    ));
    let relation = key(&plan, REL);
    let indexes = store.indexes(relation)?;
    let id = |n: u32| {
        let mut bytes = [1; 32];
        bytes[28..].copy_from_slice(&n.to_be_bytes());
        bytes
    };
    store.write(|w| {
        for n in 0..=512 {
            let mut row = empty(id(n), instance, 0, &indexes);
            row.version = 1;
            row.fields.insert(KEY.0, Stored::Int(i64::from(n)));
            if n == 0 {
                row.fields.insert(link.0, Stored::Ref(id(512)));
            }
            w.upsert(relation, &row)?;
        }
        Ok(())
    })?;
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let read = CoreRead {
        worlds: &mut Worlds::default(),
        sequencer: &sequencer,
        labels: &mut labels,
    };
    assert!(matches!(
        core.subscribe(read, actor, request)?,
        ViewReply::Delivery(_)
    ));
    let views = core.bindings.peers[&actor.id].recipient.views(1).unwrap();
    assert_eq!(views[&(VIEW, 0)].rows.len(), 10);
    Ok(())
}

/// A page that has loaded a list keeps its rows and reads only the changed ones.
/// It then has the same rows as a page that loads the list.
#[test]
fn a_kept_list_equals_a_loaded_one_after_each_change() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let hash = store
        .read(|s| s.instance(Id::from_bytes(instance)))?
        .unwrap()
        .plan;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        hash,
    ));
    let relation = key(&fixture(), REL);
    let indexes = store.indexes(relation)?;
    let own = private(&did(&actor.principal.0));
    let by = |name: &str| client::supplied_label(name.into());
    let interned = labels.intern_labels(&mut store, &[own, by("ana"), by("bo")])?;
    let [own, ana, bo] = interned[..] else {
        panic!("Missing class")
    };
    let sibling = [3; 32];
    let mut version = 0;
    // Writes the row with a new content, or removes it if it gets no owner.
    let mut write = |store: &mut Store, id, owner: Option<[u8; 32]>, expiry, label| {
        version += 1;
        store.write(|w| {
            w.delete(relation, &[id; 32])?;
            let Some(owner) = owner else { return Ok(()) };
            let mut row = empty([id; 32], owner, 0, &indexes);
            row.version = version;
            row.expiry = expiry;
            row.labels.existence = label;
            row.fields.insert(KEY.0, Stored::Int(version));
            w.upsert(relation, &row)
        })
    };
    for id in 1..=4 {
        write(&mut store, id, Some(instance), None, 0)?;
    }
    write(&mut store, 5, Some(sibling), None, 0)?;
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let now = policy_time(&sequencer)?;
    let mut worlds = Worlds::default();
    let read = CoreRead {
        worlds: &mut worlds,
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let ViewReply::Delivery(_) = core.subscribe(read, actor, request)? else {
        panic!("Missing delivery")
    };
    drop(sequencer);
    let later = commonfabric_core_store::TimestampSecs(now / 1000 + 100);
    let here = Some(instance);
    let mut revision = 0;
    // The rows that change, each in a batch of its own, and whether the page
    // has to load the list again.
    for (case, rows, loads) in [
        ("added", vec![(6, here, None, 0)], Some(0)),
        ("changed", vec![(2, here, None, 0)], Some(0)),
        ("changed twice", vec![(2, here, None, 0); 2], Some(0)),
        (
            "added and changed",
            vec![(7, here, None, 0), (1, here, None, 0)],
            Some(0),
        ),
        (
            "added and removed",
            vec![(8, here, None, 0), (8, None, None, 0)],
            Some(0),
        ),
        ("of a sibling", vec![(5, Some(sibling), None, 0)], Some(0)),
        ("from a sibling", vec![(5, here, None, 0)], Some(0)),
        ("to a sibling", vec![(5, Some(sibling), None, 0)], Some(1)),
        ("removed", vec![(3, None, None, 0)], Some(1)),
        (
            "removed and added",
            vec![(4, None, None, 0), (3, here, None, 0)],
            Some(1),
        ),
        ("that expires", vec![(9, here, Some(later), 0)], Some(0)),
        (
            "of many",
            (20..40).map(|id| (id, here, None, 0)).collect(),
            Some(1),
        ),
        ("with a label", vec![(10, here, None, own)], Some(0)),
        ("without its label", vec![(10, here, None, 0)], Some(1)),
        ("by one person", vec![(11, here, None, ana)], Some(0)),
        (
            "by two people",
            vec![(12, here, None, bo), (13, here, None, ana)],
            Some(0),
        ),
        ("again", vec![(12, here, None, bo)], Some(0)),
        ("by the other person", vec![(11, here, None, bo)], Some(0)),
        (
            "in exchange",
            vec![(11, here, None, ana), (13, here, None, bo)],
            Some(0),
        ),
        ("without the first", vec![(11, here, None, bo)], Some(1)),
        ("with the first again", vec![(11, here, None, ana)], Some(0)),
    ] {
        let mut changed = vec![];
        for (id, owner, expiry, label) in rows {
            write(&mut store, id, owner, expiry, label)?;
            changed.push((relation, [id; 32]));
            worlds.mark_changed([(relation, [id; 32])].into_iter());
            worlds.settle();
        }
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let mut copies = |worlds: &mut Worlds| -> HostResult<_> {
            revision += 1;
            core.bindings.revisions.insert(relation, revision);
            world::LOADS.set(0);
            core.bindings.refresh(
                actor.id,
                &sequencer,
                &mut labels,
                now,
                None,
                vec![],
                &changed,
                worlds,
                &mut BatchDelivery::default(),
            )?;
            Ok((worlds.copies(), world::LOADS.get()))
        };
        let (kept, loaded) = copies(&mut worlds)?;
        let (fresh, _) = copies(&mut Worlds::default())?;
        assert_eq!(kept, fresh, "{case}");
        assert_eq!(fresh.len(), 1, "{case}");
        if let Some(loads) = loads
            && !cursor::check_loads()
        {
            assert_eq!(loaded, loads, "{case}");
        }
    }
    Ok(())
}

/// Two people have a page open on a list so long that each has a large kept copy.
/// A change to one row then changes both copies and loads neither again.
#[test]
fn a_change_updates_the_large_copy_of_each_reader() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
    let other = ActingSession {
        id: SessionId(2),
        principal: PrincipalId(SigningKey::from_seed(&[2; 32]).did().digest()),
    };
    store.set_member(
        commonfabric_core_store::members::Subject::Principal(other.principal),
        Some(Role::Writer),
    )?;
    core.open(&mut store)?;
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let installed = store.read(|s| s.instance(Id::from_bytes(instance)))?;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        installed.unwrap().plan,
    ));
    let relation = key(&fixture(), REL);
    let indexes = store.indexes(relation)?;
    let row = |n: u32, value| {
        let mut id = [1; 32];
        id[..4].copy_from_slice(&n.to_be_bytes());
        let mut row = empty(id, instance, 0, &indexes);
        row.version = 1;
        row.fields.insert(KEY.0, Stored::Int(value));
        row
    };
    for start in (0..25_000).step_by(1_000) {
        let mut rows = (start..start + 1_000).map(|n| row(n, 1));
        store.write(|w| rows.try_for_each(|row| w.upsert(relation, &row)))?;
    }
    let mut worlds = Worlds::default();
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    for reader in [actor, other] {
        let read = CoreRead {
            worlds: &mut worlds,
            sequencer: &sequencer,
            labels: &mut labels,
        };
        let reply = core.subscribe(read, reader, request.clone())?;
        assert!(matches!(reply, ViewReply::Delivery(_)));
        assert!(worlds.keeps_large(reader.id));
        assert!(!core.bindings.peers[&reader.id].demand[&1].remote.is_empty());
    }
    drop(sequencer);

    let mut changed = row(7, 424_242);
    changed.version = 2;
    store.write(|w| w.upsert(relation, &changed))?;
    let keys = vec![(relation, changed.id)];
    worlds.mark_changed(keys.iter().copied());
    worlds.settle();
    core.bindings.revisions.insert(relation, 1);
    let mut sequencer = Sequencer::open(&mut store, Default::default())?;
    let report = commonfabric_core_store::sequencer::BatchReport {
        durable: sequencer.durable().clone(),
        changed: keys,
        ..Default::default()
    };
    world::LOADS.set(0);
    let resources = SpaceResources {
        sequencer: &mut sequencer,
        labels: &mut labels,
        worlds: &mut worlds,
        admission_work: Default::default(),
    };
    let delivery = core.bindings.release_batch(resources, &[], report, false)?;
    assert!(delivery.disconnect.is_empty());
    assert_eq!(delivery.frames.len(), 2);
    let copies = worlds.copies();
    assert_eq!(copies.len(), 2);
    for copy in copies {
        assert!(copy.iter().any(|row| row.contains("424242")));
    }
    if !cursor::check_loads() {
        assert_eq!(world::LOADS.get(), 0);
    }
    Ok(())
}

/// A personal value takes the place of the field in the shared row, and its label
/// takes the place of the field's label. A label that only the shared row still
/// has leaves the kept copy.
#[test]
fn a_kept_list_drops_the_label_of_a_replaced_personal_value() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let column = FieldUse {
        relation: REL,
        field: KEY,
    };
    plan.interface
        .field_scopes
        .insert(column.clone(), Scope::PerUser);
    let (mut core, mut store, mut labels, actor, request) = prepared_plan(dir.path(), &plan);
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let by = |name: &str| client::supplied_label(name.into());
    let interned = labels.intern_labels(&mut store, &[by("ana"), by("bo")])?;
    let [ana, bo] = interned[..] else {
        panic!("Missing class")
    };
    let relation = key(&plan, REL);
    let mut row = empty([1; 32], instance, 0, &store.indexes(relation)?);
    row.version = 1;
    row.fields.insert(KEY.0, Stored::Int(1));
    row.field_labels.insert(KEY.0, ana);
    store.write(|w| w.upsert(relation, &row))?;
    let owner = Id::from_bytes(row.id);
    let state = commonfabric_core_store::instances::StateKey {
        site: columns::flag_key(&plan, &column),
        lineage: plan.header.lineage,
        partition: &actor.principal.0,
    };
    let assign = |store: &mut Store, label| {
        let value = commonfabric_core_store::instances::Labeled {
            value: Stored::Int(2),
            label,
        };
        store.write(|w| w.handle_state(state, owner, &value, |_, _| Ok(value.clone())))
    };
    assign(&mut store, ana)?;
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let now = policy_time(&sequencer)?;
    let mut worlds = Worlds::default();
    let read = CoreRead {
        worlds: &mut worlds,
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let ViewReply::Delivery(_) = core.subscribe(read, actor, request)? else {
        panic!("Missing delivery")
    };
    drop(sequencer);
    let mut revision = 0;
    for (case, label, loads) in [("the same", ana, 0), ("another", bo, 1), ("kept", bo, 0)] {
        assign(&mut store, label)?;
        let changed = [(relation, row.id)];
        worlds.mark_changed(changed.into_iter());
        worlds.settle();
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let mut copies = |worlds: &mut Worlds| -> HostResult<_> {
            revision += 1;
            core.bindings.revisions.insert(relation, revision);
            world::LOADS.set(0);
            core.bindings.refresh(
                actor.id,
                &sequencer,
                &mut labels,
                now,
                None,
                vec![],
                &changed,
                worlds,
                &mut BatchDelivery::default(),
            )?;
            Ok((worlds.copies(), world::LOADS.get()))
        };
        let (kept, loaded) = copies(&mut worlds)?;
        let (fresh, _) = copies(&mut Worlds::default())?;
        assert_eq!(kept, fresh, "{case}");
        assert_eq!(fresh.len(), 1, "{case}");
        if !cursor::check_loads() {
            assert_eq!(loaded, loads, "{case}");
        }
    }
    Ok(())
}

/// An event can load a whole list into the shared image. An open page then
/// keeps its own rows, and a page that does not read the whole list takes none.
#[test]
fn a_page_takes_a_loaded_list_only_when_it_reads_it() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let installed = store.read(|s| s.instance(Id::from_bytes(instance)))?;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        installed.unwrap().plan,
    ));
    let source = fixture();
    let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
    let relation = key(&plan, REL);
    let indexes = store.indexes(relation)?;
    for (id, owner) in [(1, instance), (2, instance), (3, [3; 32])] {
        let mut row = empty([id; 32], owner, 0, &indexes);
        row.version = 1;
        row.fields.insert(KEY.0, Stored::Int(id.into()));
        store.write(|w| w.upsert(relation, &row))?;
    }
    let mut worlds = Worlds::default();
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let now = policy_time(&sequencer)?;
    let read = CoreRead {
        worlds: &mut worlds,
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let reply = core.subscribe(read, actor, request)?;
    assert!(matches!(reply, ViewReply::Delivery(_)));
    let demand = &core.bindings.peers[&actor.id].demand[&1];
    assert_eq!(demand.optional, [REL].into());
    let optional = demand.optional.clone();

    // Change a row before the list enters the shared image. The page must
    // pick up its replacement even when it keeps the rest of its copy.
    drop(sequencer);
    let mut row = empty([1; 32], instance, 0, &indexes);
    row.version = 2;
    row.fields.insert(KEY.0, Stored::Int(42));
    store.write(|w| w.upsert(relation, &row))?;
    worlds.mark_changed([(relation, row.id)].into_iter());
    worlds.settle();
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let store = sequencer.store();
    let image = core.image.as_mut().unwrap();
    assert!(image.sequenced().relation(relation).is_none());
    let dependencies = &core.bindings.publication.dependencies;
    world::promote(dependencies, image, store, &plan, [REL].into())?;
    core.bindings.root = Some(image.sequenced().clone());

    let mut revision = 0;
    let mut refresh = |worlds: &mut Worlds| -> HostResult<_> {
        // A page is computed again only for a later revision of what it reads.
        revision += 1;
        core.bindings.revisions.insert(relation, revision);
        world::LOADS.set(0);
        store.take_work();
        core.bindings.refresh(
            actor.id,
            &sequencer,
            &mut labels,
            now,
            None,
            vec![],
            &[(relation, [1; 32])],
            worlds,
            &mut BatchDelivery::default(),
        )?;
        let counts = (world::LOADS.get(), store.take_work().rows_decoded);
        Ok((worlds.copies(), counts))
    };
    let (kept, counts) = refresh(&mut worlds)?;
    // Another thread starts without rows and copies the loaded ones.
    let (fresh, copied) = refresh(&mut Worlds::default())?;
    assert_eq!(kept, fresh);
    if !cursor::check_loads() {
        assert_eq!((counts, copied), ((0, 0), (1, 0)));
    }

    let policy = core
        .bindings
        .policy(instance, &plan, &labels, actor, now, None)?;
    let mut other = Worlds::default();
    let mut rows = |optional: &BTreeSet<_>| -> HostResult<_> {
        let projection = other.project_without(
            optional,
            &plan,
            core.bindings
                .viewer(actor, instance, columns::Source::Store(store)),
            &policy,
            &labels,
            core.bindings.root.as_ref().unwrap(),
            None,
        )?;
        Ok((
            projection.loaded.contains(&REL),
            projection.world.rows.len(),
        ))
    };
    let without = rows(&optional)?;
    let with = rows(&BTreeSet::new())?;
    assert_eq!((without.0, with.0), (false, true));
    assert_eq!(with.1 - without.1, 2);
    // A page that shares the copy keeps the rows that an event needed.
    assert_eq!(rows(&optional)?, with);
    Ok(())
}

/// A page loads its rows only after a change to something that it shows or to
/// its reader, or when one of its rows expires. A row whose label ends at some
/// time has no position for that, so its page loads its rows at each change.
#[test]
fn a_page_loads_nothing_for_a_change_that_it_does_not_show() -> HostResult<()> {
    counts_loads(false)
}

/// The same holds for a page with a place for another instance, as long as none
/// is there.
#[test]
fn a_page_with_an_empty_place_loads_nothing_for_a_change_that_it_does_not_show() -> HostResult<()> {
    counts_loads(true)
}

fn counts_loads(place: bool) -> HostResult<()> {
    #[derive(Clone, Copy, Debug)]
    enum Change {
        None,
        Row(RelationId, u8),
        Labeled(RelationId, u8),
        /// A commit that names no rows, after which the image is loaded again.
        Unnamed(RelationId, u8),
        Role(Role),
        /// Another person got or lost a role. A page can show that nobody may
        /// make its request.
        Members,
    }
    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let hidden = RelationId(57);
    let mut extra = plan.relations[&REL].clone();
    extra.row_type = TypeId(plan.types.len() as u32);
    plan.types.push(plan.types[ROW.0 as usize].clone());
    plan.relations.insert(hidden, extra);
    let (mut core, mut store, mut labels, actor, request) = prepared_plan(dir.path(), &plan);
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let hash = store
        .read(|s| s.instance(Id::from_bytes(instance)))?
        .unwrap()
        .plan;
    let state = core.bindings.installations.get_mut(&instance).unwrap();
    Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
        instance,
        actor.principal,
        hash,
    ));
    let write = |store: &mut Store, relation, id, expiry, label| -> HostResult<()> {
        let relation = key(&plan, relation);
        let mut row = empty([id; 32], instance, 0, &store.indexes(relation)?);
        row.version = 1;
        row.expiry = expiry;
        row.labels.existence = label;
        row.fields.insert(KEY.0, Stored::Int(i64::from(id)));
        store.write(|w| w.upsert(relation, &row))?;
        Ok(())
    };
    let now = policy_time(&Sequencer::open(&mut store, Default::default())?)?;
    let end = commonfabric_core_store::TimestampSecs(now / 1000 + 1000);
    let ends = Label {
        confidentiality: vec![vec![Atom::Expires(end.0 as u64)]],
        ..Default::default()
    };
    let ends = labels.intern_labels(&mut store, &[ends])?[0];
    write(&mut store, REL, 1, None, 0)?;
    let expiry = commonfabric_core_store::TimestampSecs(now / 1000 + 100);
    write(&mut store, REL, 2, Some(expiry), 0)?;
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let read = CoreRead {
        worlds: &mut Worlds::default(),
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let ViewReply::Delivery(_) = core.subscribe(read, actor, request)? else {
        panic!("Missing delivery")
    };
    drop(sequencer);
    let peer = core.bindings.peers.get_mut(&actor.id).unwrap();
    let demand = peer.demand.get_mut(&1).unwrap();
    demand.shows_exports = place;
    demand.reads_members = place;

    let mut revision = 0;
    // The change, the seconds since the start, and what they cost and show. The
    // page has taken its time from the clock since then, so the first change is
    // some seconds later.
    for (change, time, [loads, deltas, rows]) in [
        (Change::Row(hidden, 3), 10, [0, 0, 2]),
        (Change::Row(REL, 4), 11, [1, 1, 3]),
        (Change::Row(hidden, 5), 12, [0, 0, 3]),
        (Change::None, 12, [0, 0, 3]),
        // The row can be read in the second in which it expires.
        (Change::Row(hidden, 6), 100, [0, 0, 3]),
        (Change::Row(hidden, 7), 101, [1, 1, 2]),
        (Change::Row(hidden, 8), 102, [0, 0, 2]),
        (Change::Role(Role::Reader), 103, [1, 1, 2]),
        (Change::Row(hidden, 9), 104, [0, 0, 2]),
        (Change::Role(Role::Writer), 104, [1, 1, 2]),
        (Change::Row(hidden, 14), 104, [0, 0, 2]),
        (Change::Members, 104, [1, 0, 2]),
        (Change::None, 104, [0, 0, 2]),
        (Change::Unnamed(REL, 10), 105, [1, 1, 3]),
        (Change::Row(hidden, 11), 106, [0, 0, 3]),
        // The class of a label does not hold its deadline, so nobody may read
        // the row and the list is refused.
        (Change::Labeled(REL, 12), 107, [1, 1, 0]),
        (Change::Row(hidden, 13), 108, [1, 0, 0]),
    ] {
        let mut changed = vec![];
        match change {
            Change::None => {}
            Change::Role(role) => {
                use commonfabric_core_store::members::Subject;
                let other = Subject::Principal(PrincipalId([7; 32]));
                store.set_member(other, Some(Role::Owner))?;
                store.set_member(Subject::Principal(actor.principal), Some(role))?;
                core.bindings.roots.roles =
                    commonfabric_core_exec::roles::SpaceRoles::new(store.members());
            }
            Change::Members => core.bindings.publication.role_revision += 1,
            Change::Unnamed(relation, id) => {
                write(&mut store, relation, id, None, 0)?;
                revision += 1;
                core.bindings.loaded = revision;
            }
            Change::Row(relation, id) | Change::Labeled(relation, id) => {
                // The deadline of a stored label is the expiry of its row.
                let (expiry, label) = match change {
                    Change::Labeled(..) => (Some(end), ends),
                    _ => (None, 0),
                };
                write(&mut store, relation, id, expiry, label)?;
                revision += 1;
                changed.push((key(&plan, relation), [id; 32]));
                core.bindings
                    .revisions
                    .insert(key(&plan, relation), revision);
            }
        }
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        world::LOADS.set(0);
        let frame = core.bindings.refresh(
            actor.id,
            &sequencer,
            &mut labels,
            now + time * 1000,
            None,
            vec![],
            &changed,
            // A worker of a batch starts without a copy.
            &mut Worlds::default(),
            &mut BatchDelivery::default(),
        )?;
        let case = format!("{change:?} after {time} s");
        if !cursor::check_loads() {
            assert_eq!(world::LOADS.get().min(1), loads, "{case}");
        }
        assert_eq!(frame.deltas.len(), deltas, "{case}");
        let shown = &core.bindings.peers[&actor.id].recipient.views(1).unwrap()[&(VIEW, 0)];
        assert_eq!(shown.rows.len(), rows, "{case}");
    }
    Ok(())
}

#[test]
fn a_reference_in_a_field_outside_the_plan_names_no_removed_row() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let nested = NestedProvider::write(dir.path(), fixture());
    let mut demand = nested.demand(&nested.catalog(dir.path())?);
    demand.targets.insert(REL);
    let mut row = image::Row::default();
    row.fields.insert(42, Stored::Ref([7; 32]));
    let rows = [confirmed_row(REL, row)];
    let image = MemoryImage::new(Default::default());
    let reader = Reader::from(PrincipalId([1; 32]));
    let removed = demand.removed(image.sequenced(), &nested.root, &reader, |_| true, &rows)?;
    assert!(removed.is_empty());
    Ok(())
}

/// An answer about a named row must not tell a reader that a row exists whose
/// label hides it from them.
#[test]
fn a_reader_knows_of_a_row_only_if_its_label_allows_it() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (core, mut store, mut labels, actor, _) = prepared_plan(dir.path(), &fixture());
    let own = Atom::User(did(&actor.principal.0));
    let other = Atom::User(did(&[7; 32]));
    // Each inner list names people of whom one is enough.
    let readers = [
        vec![vec![own.clone()]],
        vec![vec![other.clone()]],
        vec![vec![own.clone(), other.clone()]],
        vec![vec![own], vec![other]],
    ];
    let stored = readers.map(|confidentiality| Label {
        confidentiality,
        ..Default::default()
    });
    let classes = labels.intern_labels(&mut store, &stored)?;
    let policy = BrowserPolicy {
        position: labels.position(),
        time: 5,
        ..Default::default()
    };
    let session = BrowserSession {
        principal: did(&actor.principal.0),
        id: vec![],
    };
    let knows = core.bindings.knows(actor, &session, &policy, &labels)?;
    let knows = |class| {
        let mut row = image::Row::default();
        row.labels.existence = class;
        knows(&row)
    };
    assert!(knows(0), "a public row");
    let known: Vec<_> = classes.iter().copied().map(knows).collect();
    assert_eq!(known, [true, false, true, false]);
    assert!(!knows(u32::MAX), "a label that the store does not have");
    Ok(())
}

#[test]
fn refused_first_image_rolls_back_new_and_replacement_registrations() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, mut request) = prepared_scan(dir.path());
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let mut worlds = Worlds::default();
    let mut subscribe = |core: &mut ExecSpaceCore, worlds: &mut Worlds, request| {
        core.subscribe(
            CoreRead {
                worlds,
                sequencer: &sequencer,
                labels: &mut labels,
            },
            actor,
            request,
        )
    };
    assert!(matches!(
        subscribe(&mut core, &mut worlds, request.clone())?,
        ViewReply::Delivery(_)
    ));
    let previous = worlds.active.clone();
    let original = request.sub_id;
    let admitted = core.subscription_requests(actor.id);
    assert!(previous.contains_key(&(actor.id, original)));
    assert_eq!(admitted, [(original, request.request_id)]);

    // Keep the request valid through hydration. The recipient rejects the
    // checked first image at admission because it belongs to another session.
    core.bindings.peers.get_mut(&actor.id).unwrap().session.id[0] ^= 1;
    for sub in [original + 1, original] {
        request.sub_id = sub;
        request.request_id += 1;
        assert!(matches!(
            subscribe(&mut core, &mut worlds, request.clone())?,
            ViewReply::Refusal(Refusal::Refused)
        ));
        assert_eq!(worlds.active, previous);
        assert_eq!(core.subscription_requests(actor.id), admitted);
    }
    Ok(())
}

/// A change during the wait of a refused page is answered at once with the time
/// that is left. After that time the page is evaluated, although nothing else
/// changes and the server has forgotten that it refused the page.
#[test]
fn a_change_during_the_wait_of_a_refused_page_is_not_lost() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
    let relation = key(&fixture(), REL);
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let indexes = store.indexes(relation)?;
    for n in [1, 2] {
        let mut row = empty([n; 32], instance, 0, &indexes);
        row.version = 1;
        row.fields.insert(KEY.0, Stored::Int(n.into()));
        store.write(|w| w.upsert(relation, &row))?;
    }
    let mut worlds = Worlds::default();
    let seconds = std::time::Duration::from_secs;
    let refused = std::time::Instant::now();
    let time = {
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let read = CoreRead {
            worlds: &mut worlds,
            sequencer: &sequencer,
            labels: &mut labels,
        };
        let image = core.image.as_mut().unwrap();
        core.bindings.keep_refused(image, &read, actor, &request)?;
        policy_time(&sequencer)?
    };
    core.bindings
        .begin_wait(actor.id, &request, refused, seconds(2));
    let root = core.image.as_ref().unwrap().sequenced().clone();
    core.bindings.publish(&root);

    // The published image holds the short list with both rows, as the image
    // before a commit does when the commit removes one of them.
    let mut asked = vec![];
    for n in [1, 2] {
        let id = [n; 32];
        store.write(|w| w.delete(relation, &id))?;
        let now = refused + seconds(10 * u64::from(n));
        let bindings = &mut core.bindings;
        asked.extend(bindings.take_changed(&store, &labels, &[(relation, id)], time, now));
    }
    let reopen = crate::queue::Reopen {
        session: actor.id,
        sub_id: request.sub_id,
        request_id: request.request_id,
        wait: seconds(30),
    };
    assert_eq!(asked, [reopen]);

    let again = SubscribeMessage {
        request_id: request.request_id + 1,
        ..request
    };
    let left = |second| core.wait_left(actor.id, &again, refused + seconds(second));
    assert_eq!((left(39), left(40)), (Some(seconds(1)), None));
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let read = CoreRead {
        worlds: &mut worlds,
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let reply = core.subscribe(read, actor, again.clone())?;
    assert!(matches!(reply, ViewReply::Delivery(_)));
    // The page is within the limits, so no time is left even at the start.
    assert_eq!(core.wait_left(actor.id, &again, refused), None);
    Ok(())
}

/// The engine loads a list for a refused page up to a bound. It finds a new
/// row of a longer list in the store, but no removed one.
#[test]
fn a_refused_page_loads_only_a_short_list() -> HostResult<()> {
    for long in [false, true] {
        let dir = tempfile::tempdir()?;
        let (mut core, mut store, labels, actor, request) = prepared_scan(dir.path());
        let instance: [u8; 32] = request.instance.as_slice().try_into()?;
        let relation = key(&fixture(), REL);
        let indexes = store.indexes(relation)?;
        let row = |n: u32| {
            let mut id = [0; 32];
            id[..4].copy_from_slice(&n.to_be_bytes());
            let mut row = empty(id, instance, 0, &indexes);
            row.version = 1;
            row.fields.insert(KEY.0, Stored::Int(i64::from(n)));
            row
        };
        let rows = u32::try_from(refused::MAX_LOADED_ROWS)? + u32::from(long);
        // One transaction with all the rows is over the limit of the write-ahead log.
        for first in (1..=rows).step_by(1_000) {
            let last = rows.min(first + 999);
            store.write(|w| (first..=last).try_for_each(|n| w.upsert(relation, &row(n))))?;
        }

        let time = {
            let (mut worlds, mut labels) = (Worlds::default(), LabelStore::open(&store)?);
            let sequencer = Sequencer::open(&mut store, Default::default())?;
            let read = CoreRead {
                worlds: &mut worlds,
                sequencer: &sequencer,
                labels: &mut labels,
            };
            let image = core.image.as_mut().unwrap();
            core.bindings.keep_refused(image, &read, actor, &request)?;
            policy_time(&sequencer)?
        };
        let root = core.image.as_ref().unwrap().sequenced().clone();
        assert_eq!(root.relation(relation).is_some(), !long);
        core.bindings.publish(&root);

        let now = std::time::Instant::now();
        let asked = || {
            vec![crate::queue::Reopen {
                session: actor.id,
                sub_id: request.sub_id,
                request_id: request.request_id,
                wait: refused::MIN_WAIT,
            }]
        };
        let removed = row(1).id;
        store.write(|w| w.delete(relation, &removed))?;
        let changed = [(relation, removed)];
        let ready = core
            .bindings
            .take_changed(&store, &labels, &changed, time, now);
        assert_eq!(ready, if long { vec![] } else { asked() });
        if long {
            let added = row(rows + 1);
            store.write(|w| w.upsert(relation, &added))?;
            // The first group contains only removals from an unloaded list.
            let mut changed = vec![];
            store.write(|w| {
                for n in 2..=1_001 {
                    let id = row(n).id;
                    w.delete(relation, &id)?;
                    changed.push((relation, id));
                }
                Ok(())
            })?;
            changed.push((relation, added.id));
            let ready = core
                .bindings
                .take_changed(&store, &labels, &changed, time, now);
            assert_eq!(ready, asked());
        }
    }
    Ok(())
}

#[test]
fn projection_reset_registers_only_surviving_browser_demand() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
    let mut worlds = Worlds::default();
    let reply = core.subscribe(
        CoreRead {
            worlds: &mut worlds,
            sequencer: &Sequencer::open(&mut store, Default::default())?,
            labels: &mut labels,
        },
        actor,
        request,
    )?;
    let ViewReply::Delivery(first) = reply else {
        panic!("Missing subscription")
    };
    let initial = worlds.active.clone();
    assert_eq!(initial.len(), 1);
    worlds.reset(&core);
    assert_eq!(worlds.active, initial);

    // A view can be withdrawn through a different worker-local cache.
    let sub = first.sub_id;
    let demand = &core.bindings.peers[&actor.id].demand[&sub];
    let instance = demand.subscription.instance.as_slice().try_into().unwrap();
    let plan = demand.subscription.plan;
    assert!(core.mounted(actor.id, instance, plan));
    let peer = core.bindings.peers.get_mut(&actor.id).unwrap();
    peer.demand.get_mut(&sub).unwrap().withdrawn = Some(Box::new(first));
    assert!(!core.mounted(actor.id, instance, plan));
    worlds.reset(&core);
    assert!(worlds.active.is_empty());
    let peer = core.bindings.peers.get_mut(&actor.id).unwrap();
    peer.demand.get_mut(&sub).unwrap().withdrawn = None;
    assert!(core.mounted(actor.id, instance, plan));
    worlds.reset(&core);
    assert_eq!(worlds.active, initial);

    // Source installation retires the peer directly, without unsubscribe.
    core.bindings
        .replace_assets(Arc::new(PlanAssets::default()));
    assert!(core.bindings.peers.is_empty());
    core.pattern_committed();
    core.refresh_indexes(&mut store, &mut worlds)?;
    assert!(worlds.active.is_empty());
    Ok(())
}

#[test]
fn presence_updates_follow_demand_and_policy_positions_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut core, mut store, mut labels, actor, request) = prepared_scan(dir.path());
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
    let plans = SpacePlans::default();
    let initial = plans.imports(&store, root).unwrap();
    let same = |again: &PlanAssets| {
        assert_eq!(again.entries.len(), 2);
        for (hash, plan) in &initial.entries {
            assert!(Arc::ptr_eq(plan, &again.entries[hash]));
        }
        assert!(again.root(root).is_some() && again.root(child_hash).is_none());
    };
    same(&plans.imports(&store, root).unwrap());
    let other = plans.imports(&store, child_hash).unwrap();
    assert!(other.root(child_hash).is_some());
    assert!(!other.entries.contains_key(&root));
    same(&plans.imports(&store, root).unwrap());
    plans.forget_roots();
    same(&plans.imports(&store, root).unwrap());

    // A verified child does not stand in for one that the store lost.
    let mut missing = Store::open(dir.path().join("missing-child")).unwrap();
    missing.install_plan(&parent).unwrap();
    plans.forget_roots();
    assert!(plans.imports(&missing, root).is_err());
    let bytes = encode_executable(&parent).unwrap();
    assert!(SpacePlans::default().plan(&missing, root, &bytes).is_err());

    // A branch brings the plans that the store does not have.
    let empty = Store::open(dir.path().join("empty")).unwrap();
    for (import, found) in [(&parent, false), (&child, true)] {
        let plans = SpacePlans::default();
        let imports = [LoggedArgument {
            value: encode_executable(import).unwrap(),
            label: 0,
        }];
        let private = commonfabric_core_exec::space_instance::PrivatePlan {
            root: &bytes,
            imports: &imports,
        };
        let plan = plans.private(&empty, root, private);
        assert_eq!(plan.is_ok(), found);
        assert_eq!(plans.imports(&empty, root).is_ok(), found);
    }

    // The next use notices a change through another connection.
    let path = dir.path().join("with-child");
    assert!(plans.imports(&store, root).is_ok());
    rusqlite::Connection::open(path)
        .unwrap()
        .execute("DELETE FROM plans WHERE hash = ?", [child_hash.0])
        .unwrap();
    assert!(plans.imports(&store, root).is_err());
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
fn a_change_without_a_writer_declines_its_event_and_keeps_the_rest_of_the_batch() -> HostResult<()>
{
    use crate::{
        protocol::ClientMessage,
        queue::{Running, SpaceConfig},
    };
    use commonfabric_core_store::members::Subject;
    // Only the directory writer creates instances. The per-session column
    // lets the machine stage one here, after its other checks.
    let source = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession} from "@commonfabric/pattern-language";
interface Shown {}
type NoteInput={title:Default<string,"Note">};
export const Note=pattern<NoteInput,Shown>((s:PatternState<NoteInput>)=>({[UI]:<p>{s.title}</p>}));
type State={title:Default<string,"">;
 pieces:Default<{name:string;piece:InstanceRef<Shown>}[],[]>;
 marks:Default<{name:string;open:PerSession<Default<boolean,false>>}[],[]>;
 log:Default<{text:string}[],[]>};
const make=handler<void,Pick<State,"title"|"pieces">>((_,s)=>{
 s.title="Made";
 const piece:InstanceRef<Shown>=Note({title:"New"});
 s.pieces.push({name:"New",piece});
});
const mark=handler<void,Pick<State,"log"|"title">>((_,s)=>{s.log.push({text:s.title+"!"});});
export const Board=pattern((s:PatternState<State>)=>({[UI]:<div><span>{s.title}</span>
 <button onClick={make(s)}>Make</button><button onClick={mark(s)}>Mark</button>
 {s.pieces.map(t=><p>{t.name}</p>)}{s.log.map(l=><p>{l.text}</p>)}
 {s.marks.map(m=><p>{m.name}{m.open?"open":"shut"}</p>)}
</div>}));
"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir()?;
    let plan = decode_executable(&compiled.plan_bytes)?;
    let hash = write(dir.path(), &plan);
    let mut paths = vec![
        dir.path()
            .join(format!("{}.plan", crate::auth::hex(&hash.0))),
    ];
    for link in &compiled.links {
        let path = dir
            .path()
            .join(format!("{}.plan", crate::auth::hex(&link.plan_hash)));
        std::fs::write(&path, &link.plan_bytes)?;
        paths.push(path);
    }
    let lock = &compiled.updated_lock;
    let mut seed = Bootstrap::default();
    let board = lock.relations.active["entry#Board/PerSpace"];
    for (name, &field) in &lock.fields[&board].active {
        for kind in ["input", "state"] {
            let input = lock.exports.active[&format!("{kind}:entry#Board.{name}")];
            seed.inputs.push([input, board, field]);
        }
    }
    let members = [1, 2].map(|n| PrincipalId(SigningKey::from_seed(&[n; 32]).did().digest()));
    let mut core = ExecSpaceCore::new(Arc::new(PlanAssets::load(&paths)?), members.to_vec(), seed);
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let config = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("db"),
        limits: Default::default(),
    };
    let mut store = Store::open(&config.database)?;
    store.set_member(Subject::Principal(members[0]), Some(Role::Owner))?;
    store.set_member(Subject::Principal(members[1]), Some(Role::Writer))?;
    let queue = config.queue(true)?;
    let running = Running::from_store(store, &config, &mut core, &queue, None)?;
    let (mut store, _paused) = running.pause();
    let instance = store.configured_instance(plan.header.lineage)?;
    let mut sessions = vec![];
    for (n, (member, handler)) in [
        (members[0], "make"),
        (members[1], "mark"),
        (members[0], "mark"),
    ]
    .into_iter()
    .enumerate()
    {
        let (session, output) = queue.connect(member, member).unwrap();
        let event = EventMessage {
            space: config.id.clone(),
            instance: instance.as_bytes().to_vec(),
            handler: lock.handlers.active[&format!("entry#{handler}")],
            owning_row: None,
            plan: Some(hash.0),
            arguments: vec![0; 4],
            client_event_id: vec![n as u8; 32],
            created_at_ms: crate::lifecycle::now() as f64,
            evidence: None,
            dependencies: vec![],
            session_values: vec![],
            statement: vec![],
        };
        queue.request(session.clone(), ClientMessage::Event(event), 1)?;
        sessions.push((session, output));
    }
    let batch = queue.take_step().unwrap().batch().unwrap();
    assert_eq!(batch.events.len(), 3);
    let mut labels = LabelStore::open(&store)?;
    let mut sequencer = Sequencer::open(&mut store, Default::default())?;
    let delivery = core.batch(
        SpaceResources {
            sequencer: &mut sequencer,
            labels: &mut labels,
            worlds: &mut Default::default(),
            admission_work: Default::default(),
        },
        &batch.events,
    )?;
    let settled = delivery
        .outcomes
        .into_iter()
        .map(|outcome| match outcome {
            Outcome::Receipt(receipt) => receipt.disposition,
            other => panic!("Expected a receipt, got {other:?}"),
        })
        .collect::<Vec<_>>();
    assert!(
        matches!(&settled[0], Disposition::Refused { reason }
            if reason.class() == ReasonClass::Policy),
        "{settled:?}"
    );
    for disposition in &settled[1..] {
        assert!(
            matches!(disposition, Disposition::Committed { .. }),
            "{settled:?}"
        );
    }
    drop(sequencer);
    let read = |name: &str| {
        let (relation, field) = lock
            .fields
            .iter()
            .find_map(|(r, f)| Some((RelationId(*r), *f.active.get(name)?)))
            .unwrap();
        let rows = store.read(|s| s.scan_relation(key(&plan, relation)))?;
        HostResult::Ok(
            rows.into_iter()
                .filter_map(|row| row.fields.get(&field).cloned())
                .collect::<Vec<_>>(),
        )
    };
    assert!(read("piece")?.is_empty());
    // The refused handler wrote a title that no later event may read.
    assert_eq!(read("text")?, vec![Stored::Text(b"!".to_vec()); 2]);
    Ok(())
}

/// A place can keep the readers that it declares and also the evidence of who
/// wrote the value (LABEL-130). The queue stores only labels that the space has.
#[test]
fn a_space_has_the_labels_of_what_a_person_stores_in_a_place_that_names_them() {
    let compiled = compile(
        r#"
import {pattern, type AnyOf, type Confidential, type CurrentPrincipal, type Default,
    type PatternState, type Principal, type RepresentsCurrentUser,
    type UserRole} from "@commonfabric/pattern-language";
type Person = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
type Shared = readonly [AnyOf<readonly [Person, UserRole<"baker">]>];
interface Review {
    by: RepresentsCurrentUser<Principal>;
    hint: Confidential<string, readonly [Person]>;
}
interface State {
    baker: Principal;
    reviews: Confidential<Default<Review[], []>, Shared>;
    open: Default<string, "">;
}
export const Page = pattern((s: PatternState<State>) => ({open: s.open}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let ada = PrincipalId([2; 32]);
    let name = subject(ada);
    let baker = compiled.updated_lock.exports.active["input:entry#Page.baker"];
    let roles = [(InputId(baker), vec!["did:key:baker".to_owned()])].into();
    let labels = stored_labels(&plan, ada, |policy| audience(policy, &name, &roles));

    let shapes = |labels: Vec<Label>| {
        let shapes = labels.into_iter().map(FactoredLabel::try_from);
        shapes.collect::<Result<Vec<_>, _>>().unwrap()
    };
    let user = |name: &str| Atom::User(name.into());
    let shared = vec![user(&name), user("did:key:baker")];
    let represents = IntegrityAtom::RepresentsPrincipal {
        subject: name.clone(),
    };
    // The review, its `by`, and its `hint`, which declares fewer readers.
    let expected = shapes(vec![
        Label {
            confidentiality: vec![shared.clone()],
            integrity: vec![],
        },
        Label {
            confidentiality: vec![shared.clone()],
            integrity: vec![represents],
        },
        Label {
            confidentiality: vec![shared, vec![user(&name)]],
            integrity: vec![],
        },
    ]);
    let found = shapes(labels);
    for shape in &found {
        assert!(
            expected
                .iter()
                .any(|allowed| allowed.confidentiality() == shape.confidentiality()),
            "Unexpected readers in {shape:?}"
        );
    }
    for shape in expected {
        assert!(found.contains(&shape), "{shape:?} is not in {found:?}");
    }
}

/// A row that a new instance starts with has no label, so it takes no private
/// value. An argument keeps the label of each value in it.
#[test]
fn a_new_instance_takes_no_row_that_holds_a_private_value() {
    use commonfabric_core_exec::Datum;
    let compiled = compile(
        r#"
import {pattern,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; words:string[][]};
export default pattern((s:PatternState<State>)=>({
    first:s.items.at(0)?.title, words:s.words.length, [UI]:<p>Items</p>
}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    // A stored field also has a writable input, which is neither.
    let is_rows = |input: &InputId| plan.list_input(*input).is_some();
    let is_list = |input: &InputId| {
        let ty = plan.inputs[input].ty;
        matches!(plan.types[ty.0 as usize], TypeDef::Array { .. })
    };
    let mut inputs = plan.inputs.keys().copied();
    let items = inputs.clone().find(is_rows).unwrap();
    let words = inputs
        .find(|input| is_list(input) && !is_rows(input))
        .unwrap();
    let row_type = plan.list_input(items).unwrap();
    let stored = plan.relations.iter().find(|(_, r)| r.row_type == row_type);
    let (&relation, definition) = stored.unwrap();
    let &title = definition.fields.keys().next().unwrap();

    let mut labels = commonfabric_core_kernel::LabelDictionary::new();
    let secret = labels.intern(private(&did(&[2; 32]))).unwrap();
    let public = labels.public();
    let list = |item| Datum::new(Value::Array(vec![item]), public.clone());
    let record = |field, value| Datum::new(Value::Record([(field, value)].into()), public.clone());
    for (label, taken) in [(public.clone(), true), (secret, false)] {
        let text = Datum::new(Value::Text("text".into()), label);
        let nested = list(list(text.clone()));
        let arguments = [(words, nested.clone())].into();
        let (bound, rows) = composition::first_rows(&plan, &arguments, &labels).unwrap();
        assert_eq!((bound, rows.is_empty()), ([(words, nested)].into(), true));

        let first = record(relation.0, list(record(title.0, text)));
        let made = composition::first_rows(&plan, &[(items, first)].into(), &labels);
        assert_eq!(made.is_ok(), taken);
        if let Ok((bound, rows)) = made {
            assert!(bound.is_empty() && rows.contains_key(&relation));
        }
    }
}

// Only an event that can write the list of a role ends its batch. A message that
// holds its author does not.
#[test]
fn an_event_that_can_change_a_role_ends_its_batch() {
    use crate::directory::application::inputs::may_change_a_role;
    let compiled = compile(
        r#"
import {handler,pattern,UI,type Confidential,type Default,type PatternState,type Principal,type UserRole} from "@commonfabric/pattern-language";
type State={bakers:Principal[];title:Default<string,"">;
 notes:Default<{author:Principal;text:Confidential<string,readonly [UserRole<"bakers">]>}[],[]>};
const join=handler<void,State>((_,s,{issuer})=>{s.bakers=[...s.bakers,issuer];});
const rename=handler<void,State>((_,s)=>{s.title="New";});
const say=handler<void,State>((_,s,{issuer})=>{s.notes.push({author:issuer,text:"Hello"});});
export const Page=pattern((s:PatternState<State>)=>({join:join(s),rename:rename(s),say:say(s),
 [UI]:<div>{s.title}{s.notes.map(note=><p>{note.text}</p>)}</div>}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let relation = lock.relations.active["entry#Page/PerSpace"];
    let place = FieldUse {
        relation: RelationId(relation),
        field: FieldId(lock.fields[&relation].active["bakers"]),
    };
    for (name, expected) in [("join", true), ("rename", false), ("say", false)] {
        let handler = HandlerId(lock.handlers.active[&format!("entry#{name}")]);
        let ends = may_change_a_role(&plan, handler, |field| field == place);
        assert_eq!(ends, expected, "{name}");
        assert!(!may_change_a_role(&plan, handler, |_| false), "{name}");
    }
}

/// Compiles a module that needs no import of another module.
pub(super) fn compile(source: &str) -> Box<commonfabric_core_compiler::CompiledPlan> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    match response {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => compiled,
        response => panic!("{response:?}"),
    }
}

/// Opens a page with `content` in a space whose root offers a profile, and
/// returns whether the page follows that profile.
fn follows_profile(content: &str) -> HostResult<bool> {
    const PROFILE: [u8; 32] = [7; 32];
    let root = compile(
        r#"
import {pattern,UI,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type ProfileView = {displayName:string};
type State = {profiles:Default<{target:InstanceRef<ProfileView>}[],[]>};
export const Root = pattern((s:PatternState<State>)=>({
    profile:s.profiles.at(0)?.target, [UI]:<p>Root</p>
}));
"#,
    );
    let page = compile(&format!(
        r#"
import {{pattern,UI,type PatternState,type Wish,type InstanceRef}} from "@commonfabric/pattern-language";
type ProfileView = {{displayName:string}};
type State = {{profile?:Wish<InstanceRef<ProfileView>,"space","profile">}};
export const Page = pattern((s:PatternState<State>)=>({{[UI]:<main>{content}</main>}}));
"#
    ));
    let dir = tempfile::tempdir()?;
    let plans = [&root, &page].map(|compiled| decode_executable(&compiled.plan_bytes).unwrap());
    let paths = plans.each_ref().map(|plan| {
        let hash = write(dir.path(), plan);
        dir.path()
            .join(format!("{}.plan", crate::auth::hex(&hash.0)))
    });
    let assets = Arc::new(PlanAssets::load(&paths)?);
    let actor = ActingSession {
        id: SessionId(1),
        principal: PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest()),
    };
    let mut store = Store::open(dir.path().join("db"))?;
    store.set_member(
        commonfabric_core_store::members::Subject::Principal(actor.principal),
        Some(Role::Owner),
    )?;
    let open = |store: &mut Store| -> HostResult<_> {
        let mut core =
            ExecSpaceCore::new(assets.clone(), vec![actor.principal], Bootstrap::default());
        core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
        core.open(store)?;
        Ok(core)
    };
    drop(open(&mut store)?);

    let [root_instance, page_instance] = plans
        .each_ref()
        .map(|plan| store.configured_instance(plan.header.lineage).unwrap());
    let lock = &root.updated_lock;
    let (relation, field) = lock
        .fields
        .iter()
        .find_map(|(relation, fields)| Some((*relation, *fields.active.get("target")?)))
        .ok_or("Missing field")?;
    let relation = key(&plans[0], RelationId(relation));
    let indexes = store.indexes(relation)?;
    let mut row = empty([8; 32], actor.principal.0, 0, &indexes);
    row.version = 1;
    row.fields.insert(field, Stored::Ref(PROFILE));
    store.write(|w| {
        w.upsert(relation, &row)?;
        w.set_root(Some(root_instance))
    })?;

    let mut core = open(&mut store)?;
    let mut labels = LabelStore::open(&store)?;
    let mut request = scan_request(page_instance);
    request.view = page.updated_lock.views.active["entry#Page.[UI]"];
    core.prepare_view(&mut store, &labels, actor, &request)?;
    let sequencer = Sequencer::open(&mut store, Default::default())?;
    let read = CoreRead {
        worlds: &mut Worlds::default(),
        sequencer: &sequencer,
        labels: &mut labels,
    };
    let ViewReply::Delivery(_) = core.subscribe(read, actor, request)? else {
        panic!("Missing delivery")
    };
    let demand = &core.bindings.peers[&actor.id].demand[&1];
    Ok(demand.targets_read.contains(&Target::Handle(PROFILE)))
}

#[test]
fn a_page_follows_a_profile_only_if_it_reads_its_lookup() -> HostResult<()> {
    assert!(follows_profile(
        "{s.profile===undefined ? <p>None</p> : <p>Some</p>}"
    )?);
    assert!(!follows_profile("<p>Nothing</p>")?);
    Ok(())
}

#[test]
fn a_directory_refuses_an_installation_without_its_program_unless_it_was_removed() -> HostResult<()>
{
    use commonfabric_core_exec::space_instance::{Genesis, Session, SpaceInstance};

    let owner = PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest());
    let check = |space: &SpaceInstance| -> HostResult<()> {
        let root = space.store().read(|s| s.root_instance())?;
        let assets = PlanAssets::directory(space, root, &Default::default())?;
        let mut core = ExecSpaceCore::new(assets, vec![owner], Default::default());
        core.bind_directory_instances(space)?;
        core.bindings.preflight(space.store())
    };
    for removed in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("db");
        let hashes = [1, 2].map(|n| {
            let mut plan = fixture();
            plan.header.lineage = LineageId([n; 32]);
            write(dir.path(), &plan)
        });
        let paths = hashes.map(|hash| {
            dir.path()
                .join(format!("{}.plan", crate::auth::hex(&hash.0)))
        });
        let genesis = Genesis {
            space_id: [7; 32],
            first_owner: owner,
            root_lineage: None,
            created_at_ms: 0,
        };
        let mut store = SpaceInstance::create(Store::open(&path)?, genesis, true)?.into_store()?;
        let assets = Arc::new(PlanAssets::load(&paths)?);
        let mut core = ExecSpaceCore::new(assets, vec![owner], Default::default());
        core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
        core.open(&mut store)?;
        let instance = store.configured_instance(LineageId([2; 32]))?;

        let mut space = SpaceInstance::open(store, true)?;
        check(&space)?;
        if removed {
            let session = Session {
                principal: owner,
                session_signing_key: [0; 32],
                acts_for: false,
            };
            space.remove(session, instance, 1).unwrap();
            check(&space)?;
        }
        space.into_store()?.park()?;
        let deleted = rusqlite::Connection::open(&path)?
            .execute("DELETE FROM plans WHERE hash = ?", [hashes[1].0])?;
        assert_eq!(deleted, 1);

        let space = SpaceInstance::open(Store::open(&path)?, true)?;
        let result = check(&space).map_err(|error| error.to_string());
        if removed {
            assert_eq!(result, Ok(()));
        } else {
            assert_eq!(result, Err("Missing installed lineage".into()));
        }
    }
    Ok(())
}

/// The notice of a value that is not kept goes only with a committed outcome,
/// and only to a receiver who may read the row (CALL-31).
#[test]
fn a_withheld_outcome_does_not_say_that_a_value_is_not_kept() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let (core, mut store, _, actor, request) = prepared_scan(dir.path());
    let plan = fixture();
    let relation = key(&plan, REL);
    let sender = PrincipalId([4; 32]);
    let member = commonfabric_core_store::members::Subject::Principal(sender);
    store.set_member(member, Some(Role::Sender))?;
    let indexes = store.indexes(relation)?;
    let row = [5; 32];
    store.write(|w| {
        let mut row = empty(row, actor.principal.0, 0, &indexes);
        row.version = 1;
        row.fields.insert(0, Stored::Int(42));
        w.upsert(relation, &row)?;
        Ok(())
    })?;
    let target = |instance| {
        commonfabric_core_store::events::EventTarget {
            instance,
            handler: 1,
            owning_row: None,
        }
        .encode()
    };
    let lost = |field, row| NotKept::Field {
        plan: [1; 32],
        relation: REL.0,
        field,
        row,
    };
    let instance: [u8; 32] = request.instance.as_slice().try_into()?;
    let deliver = |core: &ExecSpaceCore, target: &[u8], receiver| -> HostResult<call::Outcome> {
        let mut receipt = call::Outcome {
            event: Some(vec![1; 32]),
            request: None,
            generation: 0,
            disposition: Disposition::Committed {
                positions: Default::default(),
                result: Shown::Value(Stored::Unit),
                minted: vec![],
            },
            not_kept: vec![lost(98, [6; 32]), lost(99, row), lost(99, row)],
            observation: None,
        };
        Receipts::detached(&store, core)?.deliver_to(
            &store,
            (receiver, None),
            target,
            &mut receipt,
        )?;
        Ok(receipt)
    };
    // The first row is not there. The two others are one place.
    let shown = deliver(&core, &target(instance), actor.principal)?;
    assert_eq!(shown.not_kept, [lost(99, row)]);
    // The row's label does not name the sender, who may still learn that the
    // event committed.
    let shown = deliver(&core, &target(instance), sender)?;
    assert!(matches!(shown.disposition, Disposition::Committed { .. }));
    assert_eq!(shown.not_kept, []);

    let withheld = deliver(&core, &target([9; 32]), actor.principal)?;
    assert_eq!(withheld.disposition, Disposition::Undisclosed);
    assert_eq!(withheld.not_kept, []);
    Ok(())
}

/// Two readers can see the same titles even when one may not read the
/// notes beside them. Only the reader of the entire list gets stored rows.
#[test]
fn a_short_list_releases_every_field_or_only_the_finished_view() -> HostResult<()> {
    let compiled = compile(
        r#"
import { type AllowListingSkip, type Default, listWithSkip, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface State {
  items: AllowListingSkip<Default<{ title: string; note?: string }[], []>>;
}
export const Page = pattern((s: PatternState<State>) => ({
  [UI]: <main>{listWithSkip(s.items).map(i => <input value={i.title} />)}</main>
}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let (&number, fields) = lock
        .fields
        .iter()
        .find(|(_, fields)| fields.active.contains_key("note"))
        .unwrap();
    let relation = RelationId(number);
    let list = key(&plan, relation);
    let view = lock.views.active["entry#Page.[UI]"];
    // The row identifiers depend on the database's instance key. Both worlds
    // start from the same empty store so that only hidden data differs.
    let seed = tempfile::tempdir()?;
    let database = seed.path().join("db");
    Store::open(&database)?.park()?;
    enum Page {
        Added(bool),
        Configured(bool),
    }
    let subscribe =
        |hidden: Option<&str>,
         hidden_rows: u8,
         count: u8,
         added: u8,
         page: Page|
         -> HostResult<_> {
            let dir = tempfile::tempdir()?;
            std::fs::copy(&database, dir.path().join("db"))?;
            let (mut core, mut store, mut labels, actor, mut request) =
                prepared_view(dir.path(), &plan, view);
            request.include_changes = true;
            let instance: [u8; 32] = request.instance.as_slice().try_into()?;
            let hash = executable_hash(&plan).unwrap();
            let state = core.bindings.installations.get_mut(&instance).unwrap();
            Arc::make_mut(&mut state.selection).directory = Some(
                install::DirectoryInputs::unbound(instance, actor.principal, hash),
            );
            let siblings = match page {
                Page::Added(with_rows) => with_rows,
                Page::Configured(with_rows) => {
                    core.bindings.directory_instances = Some(BTreeSet::new());
                    let selection = Arc::make_mut(&mut state.selection);
                    selection.directory = None;
                    if with_rows {
                        selection.excluded.insert([3; 32]);
                    }
                    with_rows
                }
            };
            let private = labels.intern_labels(&mut store, &[private(&did(&[2; 32]))])?[0];
            let indexes = store.indexes(list)?;
            let write = |store: &mut Store, id, hidden: Option<&str>, withhold| {
                let mut row = empty([id; 32], instance, 0, &indexes);
                row.version = 1;
                row.occurrence = Some((u64::from(id) * 100).to_be_bytes().to_vec());
                row.fields
                    .insert(fields.active["title"], Stored::text(&"Read".into()));
                if let Some(note) = hidden {
                    if !note.is_empty() {
                        row.fields
                            .insert(fields.active["note"], Stored::text(&note.into()));
                    }
                    row.field_labels.insert(fields.active["note"], private);
                }
                if withhold {
                    row.labels.existence = private;
                }
                store.write(|w| w.upsert(list, &row))
            };
            for id in 1..=count {
                write(&mut store, id, if id == 1 { hidden } else { None }, false)?;
            }
            for id in 100..100 + hidden_rows {
                write(&mut store, id, None, true)?;
            }
            if siblings {
                // Force the in-memory path with more than a page of rows
                // from a sibling instance in the same relation.
                store.write(|w| {
                    for id in 0..300u16 {
                        let mut key = [150; 32];
                        key[..2].copy_from_slice(&id.to_be_bytes());
                        let mut row = empty(key, [3; 32], 0, &indexes);
                        row.version = 1;
                        row.occurrence = Some(id.to_be_bytes().to_vec());
                        row.fields
                            .insert(fields.active["title"], Stored::text(&"Other".into()));
                        w.upsert(list, &row)?;
                    }
                    Ok(())
                })?;
                world::promote(
                    &core.bindings.publication.dependencies,
                    core.image.as_mut().unwrap(),
                    &store,
                    &plan,
                    [relation].into(),
                )?;
            }
            let mut worlds = Worlds::default();
            let sequencer = Sequencer::open(&mut store, Default::default())?;
            let read = CoreRead {
                worlds: &mut worlds,
                sequencer: &sequencer,
                labels: &mut labels,
            };
            let ViewReply::Delivery(first) = core.subscribe(read, actor, request)? else {
                panic!("Missing page")
            };
            let peer = &core.bindings.peers[&actor.id];
            let rows = peer.recipient.confirmed_rows(1).collect::<Vec<_>>();
            let views = peer.recipient.views(1).unwrap();
            let shown = views
                .iter()
                .filter(|((id, _), _)| id.0 != view)
                .map(|(_, v)| v.rows.len())
                .sum::<usize>();
            let local = hidden.is_none() && hidden_rows == 0 && count <= 50;
            if local {
                assert_eq!(rows.len(), usize::from(count));
                assert_eq!(shown, 0);
                for (index, row) in rows.iter().enumerate() {
                    assert_eq!(
                        row.row.occurrence,
                        Some((index as u64).to_be_bytes().to_vec())
                    );
                }
            } else {
                assert!(rows.is_empty());
                assert_eq!(shown, usize::from(count));
            }
            if local && count == 1 {
                // No input of an unavailable instance may stay on the page.
                let state = core.bindings.installations.get_mut(&instance).unwrap();
                Arc::make_mut(&mut state.selection)
                    .directory
                    .as_mut()
                    .unwrap()
                    .invalidate_inputs();
                let delivery = core.bindings.refresh(
                    actor.id,
                    &sequencer,
                    &mut labels,
                    policy_time(&sequencer)?,
                    None,
                    vec![],
                    &[],
                    &mut worlds,
                    &mut BatchDelivery::default(),
                )?;
                assert_eq!(delivery.deltas.len(), 1);
                let peer = &core.bindings.peers[&actor.id];
                assert!(peer.demand[&1].withdrawn.is_some());
                assert_eq!(peer.recipient.confirmed_rows(1).count(), 0);
                assert!(
                    peer.recipient
                        .views(1)
                        .unwrap()
                        .values()
                        .all(|v| v.rows.is_empty())
                );
            }
            let mut withdrawal = None;
            if local && added != 0 {
                drop(sequencer);
                for revision in 1..=3 {
                    let ids = 100..100 + added;
                    let changed: Vec<_> = match revision {
                        1 => {
                            for id in ids.clone() {
                                write(&mut store, id, None, true)?;
                            }
                            ids.map(|id| (list, [id; 32])).collect()
                        }
                        2 => {
                            write(&mut store, 120, None, true)?;
                            vec![(list, [120; 32])]
                        }
                        _ => {
                            for id in ids.clone().chain([120]) {
                                store.write(|w| w.delete(list, &[id; 32]))?;
                            }
                            ids.chain([120]).map(|id| (list, [id; 32])).collect()
                        }
                    };
                    worlds.mark_changed(changed.iter().copied());
                    let head = core.image.as_ref().unwrap().sequenced().positions();
                    let mut report = BatchReport::default();
                    report.durable.generation = head.generation;
                    report.durable.batch = head.batch + revision;
                    worlds.committed(&report);
                    core.bindings.revisions.insert(list, revision);
                    let sequencer = Sequencer::open(&mut store, Default::default())?;
                    let delivery = core.bindings.refresh(
                        actor.id,
                        &sequencer,
                        &mut labels,
                        policy_time(&sequencer)?,
                        None,
                        vec![],
                        &changed,
                        &mut worlds,
                        &mut BatchDelivery::default(),
                    )?;
                    if revision == 1 {
                        assert_eq!(delivery.deltas.len(), 1);
                        withdrawal = Some((delivery.deltas, delivery.dictionaries.labels));
                    } else {
                        // Neither another hidden arrival nor the last removal
                        // changes the visible window or restarts the hold.
                        assert!(delivery.deltas.is_empty());
                    }
                    let recipient = &core.bindings.peers[&actor.id].recipient;
                    assert_eq!(recipient.confirmed_rows(1).count(), 0);
                    assert!(
                        recipient
                            .views(1)
                            .unwrap()
                            .values()
                            .any(|v| v.rows.len() == 2)
                    );
                }
            }
            Ok((
                first.rows,
                first.support_rows,
                first.dictionaries.labels,
                first.changes,
                withdrawal,
            ))
        };
    let open = |hidden: Option<&str>, hidden_rows, count, added| {
        subscribe(hidden, hidden_rows, count, added, Page::Added(false))
    };
    assert_eq!(
        open(None, 0, 2, 0)?,
        subscribe(None, 0, 2, 0, Page::Added(true))?
    );
    // Sibling owners must not affect a configured root's choice of hold.
    assert_eq!(
        subscribe(None, 0, 2, 0, Page::Configured(false))?,
        subscribe(None, 0, 2, 0, Page::Configured(true))?
    );
    let hidden = open(Some("x"), 0, 2, 0)?;
    assert_eq!(hidden, open(Some("a longer secret"), 0, 2, 0)?);
    assert_eq!(hidden, open(Some(""), 0, 2, 0)?);
    // With an output hold, an unseen row changes neither positions nor labels.
    assert_eq!(hidden, open(Some("x"), 1, 2, 0)?);
    assert_eq!(open(None, 1, 2, 0)?, open(None, 3, 2, 0)?);
    assert_eq!(open(None, 0, 2, 1)?, open(None, 0, 2, 3)?);
    open(None, 0, 1, 0)?;
    open(None, 0, 50, 0)?;
    open(None, 0, 51, 0)?;
    Ok(())
}

/// LABEL-41. A list with `listWithSkip` tells its reader nothing about a row
/// that it leaves out, also if the list then fails for another reason.
#[test]
fn a_failed_list_tells_nothing_about_a_row_that_it_left_out() -> HostResult<()> {
    let compiled = compile(
        r#"
import { type AllowListingSkip, type Default, listWithSkip, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface State { items: AllowListingSkip<Default<{ title: string }[], []>> }
const known = (title: string): boolean => {
  if (title !== "Tea") throw new Error("unknown");
  return true;
};
export const Page = pattern((s: PatternState<State>) => ({
  [UI]: <ul>{listWithSkip(s.items).filter(i => known(i.title)).map(i => <li>{i.title}</li>)}</ul>
}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let relation = lock.relations.active["entry#Page.items"];
    let title = lock.fields[&relation].active["title"];
    let list = key(&plan, RelationId(relation));
    let view = lock.views.active["entry#Page.[UI]"];
    let seed = tempfile::tempdir()?;
    let database = seed.path().join("db");
    Store::open(&database)?.park()?;
    let open = |hidden_rows: &[u8]| -> HostResult<_> {
        let dir = tempfile::tempdir()?;
        std::fs::copy(&database, dir.path().join("db"))?;
        let (mut core, mut store, mut labels, actor, request) =
            prepared_view(dir.path(), &plan, view);
        let mut session =
            crate::lifecycle::chain::direct(actor.principal, None, 1, [0; 32]).unwrap();
        session.list_reason = true;
        core.bindings.roots.sessions.insert(actor.id, session);
        let instance: [u8; 32] = request.instance.as_slice().try_into()?;
        let private = labels.intern_labels(&mut store, &[private(&did(&[2; 32]))])?[0];
        let indexes = store.indexes(list)?;
        for (id, hidden) in [(10, false)]
            .into_iter()
            .chain(hidden_rows.iter().map(|id| (*id, true)))
        {
            let mut row = empty([id; 32], instance, 0, &indexes);
            row.version = 1;
            row.occurrence = Some((u64::from(id) * 100).to_be_bytes().to_vec());
            row.fields.insert(title, Stored::text(&"Read".into()));
            if hidden {
                row.labels.existence = private;
            }
            store.write(|w| w.upsert(list, &row))?;
        }
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let read = CoreRead {
            worlds: &mut Worlds::default(),
            sequencer: &sequencer,
            labels: &mut labels,
        };
        let ViewReply::Delivery(first) = core.subscribe(read, actor, request)? else {
            panic!("Missing page")
        };
        Ok((first.rows, first.support_rows, first.dictionaries.labels))
    };
    let whole = open(&[])?;
    // Before and after the row that the list shows.
    assert_eq!(whole, open(&[5])?);
    assert_eq!(whole, open(&[15])?);
    Ok(())
}

/// A second view of a row must not send the source of a refused link.
/// A component can require a public value even on the owner's page.
#[test]
fn a_short_list_keeps_checked_destinations_on_the_server() -> HostResult<()> {
    for (body, protected) in [
        (
            r#"{s.items.map(i => <input value={i.name} />)}{s.items.map(i => <a href={i.url}>Open</a>)}"#,
            false,
        ),
        (
            r#"{s.items.map(i => <cf-input value={i.url} />)}{s.items.map(i => <p>{i.name}</p>)}"#,
            true,
        ),
    ] {
        let compiled = compile(
            &r#"
import { type Default, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface State { items: Default<{ name: string; url: string }[], []>; }
export const Page = pattern((s: PatternState<State>) => ({
  [UI]: <main>BODY</main>
}));"#
                .replace("BODY", body),
        );
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let lock = &compiled.updated_lock;
        let (&number, fields) = lock
            .fields
            .iter()
            .find(|(_, fields)| fields.active.contains_key("url"))
            .unwrap();
        let list = key(&plan, RelationId(number));
        let dir = tempfile::tempdir()?;
        let (mut core, mut store, mut labels, actor, mut request) =
            prepared_view(dir.path(), &plan, lock.views.active["entry#Page.[UI]"]);
        request.include_changes = true;
        let instance: [u8; 32] = request.instance.as_slice().try_into()?;
        let state = core.bindings.installations.get_mut(&instance).unwrap();
        Arc::make_mut(&mut state.selection).directory = Some(install::DirectoryInputs::unbound(
            instance,
            actor.principal,
            executable_hash(&plan).unwrap(),
        ));
        let mut row = empty([1; 32], instance, 0, &store.indexes(list)?);
        row.version = 1;
        row.occurrence = Some(1u64.to_be_bytes().to_vec());
        let url = fields.active["url"];
        row.fields
            .insert(fields.active["name"], Stored::text(&"Visible".into()));
        row.fields
            .insert(url, Stored::text(&"javascript:forbidden".into()));
        if protected {
            let label = labels.intern_labels(&mut store, &[private(&did(&actor.principal.0))])?[0];
            row.field_labels.insert(url, label);
        }
        store.write(|w| w.upsert(list, &row))?;
        let mut worlds = Worlds::default();
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let read = CoreRead {
            worlds: &mut worlds,
            sequencer: &sequencer,
            labels: &mut labels,
        };
        let ViewReply::Delivery(_) = core.subscribe(read, actor, request)? else {
            panic!("Missing page")
        };
        let peer = &core.bindings.peers[&actor.id];
        assert_eq!(peer.recipient.confirmed_rows(1).count(), 0);
        assert!(
            peer.recipient
                .views(1)
                .unwrap()
                .values()
                .any(|v| !v.rows.is_empty())
        );
    }
    Ok(())
}
