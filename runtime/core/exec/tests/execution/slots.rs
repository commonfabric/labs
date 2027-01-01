//! Exercises mixed member plans and keyed application mounts.

use super::*;
use commonfabric_core_exec::{
    InstalledPlan, Reference,
    eval::{OutputRow, QueryBindings, QueryOutput},
    render::{ChildKey, ChildSnapshot, Command, Composition, Snapshot},
    runtime::QueryOrder,
};
use commonfabric_core_ir::identity::Id;

const CONTRACT: InterfaceId = InterfaceId(4);
const MEMBER: TypeId = TypeId(9);
const ITEMS: RelationId = RelationId(1);
const ITEM: TypeId = TypeId(10);
const TEXT: TypeId = TypeId(11);
const INPUT: InputId = InputId(0);

fn name(value: &str) -> ExportName {
    ExportName {
        current: value.into(),
        former: Default::default(),
    }
}

fn contract() -> MinimumInterface {
    MinimumInterface {
        inputs: Default::default(),
        outputs: [(
            ExportFieldId(1),
            ContractField {
                name: name("title"),
                ty: field(TEXT),
            },
        )]
        .into(),
        queries: [(
            ExportQueryId(VIEW.0),
            ContractQuery {
                name: name("UI"),
                parameters: vec![],
                row_type: GROUP,
            },
        )]
        .into(),
        verbs: Default::default(),
        allow_skip: false,
    }
}

fn parent() -> ExecutablePlan {
    let mut plan = fixture();
    plan.interface.requires.insert(CONTRACT, contract());
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::Instance {
                interface: CONTRACT,
            },
        },
        TypeDef::Row {
            fields: [(KEY, field(MEMBER))].into(),
        },
        TypeDef::String,
    ]);
    let mut items = plan.relations[&REL].clone();
    items.row_type = ITEM;
    items.fields.get_mut(&KEY).unwrap().ty = field(MEMBER);
    plan.relations.insert(ITEMS, items);
    scan_template(&mut plan, ITEMS, ITEM);
    let item = TemplateId(1);
    plan.templates.insert(
        item,
        TemplateDef {
            view: VIEW,
            root: TemplateNode::MemberView {
                member: HoleId(0),
                interface: CONTRACT,
                view: VIEW,
            },
            holes: [(
                HoleId(0),
                Hole {
                    field: KEY,
                    ty: MEMBER,
                    sink: SinkClass::Text,
                },
            )]
            .into(),
        },
    );
    let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    root.root = TemplateNode::List {
        view: VIEW,
        item,
        key: ElementIdentity::Input { from: NodeId(0) },
        window: Window {
            order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                .map(|column| OrderKey {
                    column,
                    direction: Direction::Ascending,
                })
                .into(),
            anchor: WindowAnchor::Start,
            direction: Direction::Ascending,
            offset: None,
            count: QueryArgument::Constant { id: ConstantId(0) },
        },
    };
    plan
}

fn child(kind: u8) -> InstalledPlan {
    let mut plan = fixture();
    plan.header.lineage = LineageId([kind; 32]);
    plan.types.extend([
        TypeDef::Array { element: GROUP },
        TypeDef::Bool,
        TypeDef::String,
    ]);
    plan.interface.provides.insert(CONTRACT, contract());
    if kind != 3 {
        plan.interface.outputs.insert(
            VIEW,
            ExportOutput {
                name: name("UI"),
                row_type: GROUP,
                label: LabelExpr::Dynamic,
                fields: Default::default(),
            },
        );
    }
    plan.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(9),
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    plan.inputs.insert(
        InputId(1),
        InputDef {
            wish: None,
            scope: None,
            ty: INT,
            kind: InputKind::Value,
            default: Some(ConstantId(0)),
            requires_integrity: None,
        },
    );
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes = vec![QueryNode {
        row_type: GROUP,
        operator: Operator::Input {
            input: INPUT,
            arguments: Default::default(),
        },
    }];
    query.output.node = NodeId(0);
    query.identity = ElementIdentity::Input { from: NodeId(0) };
    query.inputs = [ViewInput::Binding { input: INPUT }].into();
    plan.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    plan.functions.truncate(2);
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    events
        .values_mut()
        .next()
        .unwrap()
        .arguments
        .insert(KEY, EventArgument::Column { field: KEY });
    InstalledPlan::install(
        &encode_executable(&plan).unwrap(),
        executable_hash(&plan).unwrap(),
    )
    .unwrap()
}

struct Provider(QueryOutput);

impl QueryBindings for Provider {
    fn input(
        &self,
        input: InputId,
        parameters: &PlanTable<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal> {
        assert_eq!(input, INPUT);
        assert!(parameters.is_empty());
        Ok(self.0.clone())
    }
    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        unreachable!()
    }
    fn project(&self, _: &Operator, _: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        unreachable!()
    }
}

struct Library {
    entries: BTreeMap<Id, (InstalledPlan, Provider)>,
    world: World,
    text: Datum,
}

fn member(kind: u8) -> Id {
    Id::from_bytes([kind; 32])
}

/// The number that a contract gives the input 1 of its patterns.
const BOUND: ExportFieldId = ExportFieldId(101);

impl Snapshot for Library {
    fn slot_input(&self, _: PlanHash, field: ExportFieldId) -> Option<InputId> {
        Some(InputId(if field == BOUND { 1 } else { field.0 }))
    }

    // The third instance supplies no state. The reader owns its minimum.
    fn has_member(&self, instance: Id) -> bool {
        instance != member(3)
    }

    fn child(
        &self,
        key: &ChildKey,
        inputs: &PlanTable<InputId, Datum>,
        _: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<ChildSnapshot<'_>, Refusal> {
        let instance = match key {
            ChildKey::Member {
                interface: CONTRACT,
                instance,
            } => *instance,
            ChildKey::Application {
                owner,
                target: SubPlanTarget::Plan { .. },
                ..
            } => {
                let Value::Int(kind) = *inputs[&InputId(1)].value else {
                    unreachable!()
                };
                assert_eq!(owner.is_some(), kind != 7);
                member(if kind == 7 { 1 } else { kind as u8 })
            }
            _ => return Err(Refusal::Missing),
        };
        let (installed, provider) = &self.entries[&instance];
        Ok(ChildSnapshot {
            confirmed: None,
            installed,
            provider: Some(provider),
            instance: instance.as_bytes().to_vec(),
            world: &self.world,
            view: VIEW,
        })
    }
    fn minimum(
        &self,
        interface: InterfaceId,
        instance: Id,
    ) -> Result<(ExportFieldId, Datum), Refusal> {
        assert_eq!((interface, instance), (CONTRACT, member(3)));
        Ok((ExportFieldId(1), self.text.clone()))
    }
}

#[test]
fn mixed_members_keep_child_events_through_moves_and_use_only_declared_minimum_text() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[6; 32]);
    let plan = parent();
    let verified = verify_plan(&plan).unwrap();
    let mut data = world(&labels);
    let mut entries = BTreeMap::new();
    let mut rows = Vec::new();
    for kind in 1..=3 {
        let id = member(kind);
        rows.push(insert_ordered(
            &mut data,
            ITEMS,
            &identity,
            &labels,
            kind.into(),
            [(KEY, Value::Reference(Reference::Handle(id)))],
        ));
        let fields = [KEY, COUNT].map(|field| {
            (
                field.0,
                Datum::new(Value::Int(kind.into()), labels.public()),
            )
        });
        let provider = Provider(QueryOutput {
            rows: vec![OutputRow {
                id,
                record: Datum::new(Value::Record(fields.into()), labels.public()),
                order: std::rc::Rc::new(QueryOrder::Ordinal(0)),
            }],
            existence: labels.public(),
            cursors: Default::default(),
        });
        entries.insert(id, (child(kind), provider));
    }
    let mut library = Library {
        entries,
        world: world(&labels),
        text: Datum::new(Value::Text("third".into()), labels.public()),
    };
    let mut composition = Composition::default();
    let refresh =
        |scene: &mut Composition, data: &World, library: &Library, labels: &mut LabelDictionary| {
            scene.refresh(
                &Evaluator::new(
                    &verified,
                    data,
                    &viewer,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &request(&verified, viewer.clone()),
                library,
                labels,
                &mut Default::default(),
                65536,
            )
        };
    let batch = refresh(&mut composition, &data, &library, &mut labels).unwrap();
    let mut mounts = BTreeMap::new();
    for command in &batch.commands {
        if let Command::MountSlot {
            instance,
            plan,
            parent,
            key: ChildKey::Member { instance: key, .. },
            ..
        } = command
        {
            assert_eq!(parent.slot, 0);
            assert_eq!(*plan, library.entries[key].0.verified().hash());
            mounts.insert(*key, *instance);
        }
    }
    assert_eq!(mounts.len(), 2);
    assert!(
        batch
            .commands
            .iter()
            .any(|c| matches!(c, Command::Minimum { text:Some(text),.. } if text == &library.text))
    );
    data.row_order.get_mut(&rows[1]).unwrap().0 = 0;
    let moved = refresh(&mut composition, &data, &library, &mut labels).unwrap();
    assert!(matches!(
        moved.commands.as_slice(),
        [Command::Render(Change::ListMove { .. })]
    ));
    for kind in 1..=2 {
        let id = member(kind);
        let child = library.entries[&id].0.verified();
        let painted = InstanceRef::Explicit(mounts[&id]);
        let (key, plan, template, row) = composition.mounted(&painted).unwrap();
        assert_eq!(plan, child.hash());
        let TemplateNode::Element { events, .. } = &child.executable().templates[&template].root
        else {
            unreachable!()
        };
        let binding = &events[&"click".into()];
        assert_eq!(
            key,
            &ChildKey::Member {
                interface: CONTRACT,
                instance: id
            }
        );
        let EventBindingTarget::Handler { handler } = binding.target else {
            unreachable!()
        };
        let EventArgument::Column { field } = binding.arguments[&KEY] else {
            unreachable!()
        };
        let value = row.unwrap().field(field).unwrap().clone();
        assert_eq!(*value.value, Value::Int(kind.into()));
        let args = Datum::new(Value::Record([(KEY.0, value)].into()), labels.public());
        let edits = Evaluator::new(
            &child,
            &library.world,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .handler(handler, vec![args], 1, &mut labels, 65536)
        .unwrap();
        assert_eq!(edits.len(), 1);
    }
    library.text.label = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("another".into())]],
            integrity: vec![],
        })
        .unwrap();
    // The member that the reader may not see leaves its own place (CLIENT-41).
    let refused = refresh(&mut composition, &data, &library, &mut labels).unwrap();
    let [
        Command::Minimum {
            parent: cleared,
            text: None,
        },
        Command::Minimum {
            parent,
            text: Some(text),
        },
    ] = refused.commands.as_slice()
    else {
        panic!("{:?}", refused.commands)
    };
    assert_eq!(cleared, parent);
    assert_eq!(
        *text.value,
        Value::Text("This page does not exist, or you cannot open it.".into())
    );
    let again = refresh(&mut composition, &data, &library, &mut labels).unwrap();
    assert_eq!(again.commands, []);
}

#[test]
fn once_and_per_row_applications_bind_the_site_and_current_owner() {
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[6; 32]);
    let viewer = session(&labels, "reader", 0);
    let mut plan = parent();
    let mut data = world(&labels);
    let mut library = Library {
        entries: Default::default(),
        world: world(&labels),
        text: Datum::new(Value::Undefined, labels.public()),
    };
    let mut owners = BTreeSet::new();
    for kind in 1..=2 {
        let key = insert_ordered(
            &mut data,
            REL,
            &identity,
            &labels,
            kind as u64,
            [(KEY, Value::Int(kind))],
        );
        owners.insert(Some(key.id));
        let provider = Provider(QueryOutput {
            existence: labels.public(),
            rows: vec![],
            cursors: Default::default(),
        });
        library
            .entries
            .insert(member(kind as u8), (child(1), provider));
    }
    let installed = &library.entries[&member(1)].0;
    let target = SubPlanTarget::Plan {
        hash: installed.verified().hash(),
    };
    plan.queries.get_mut(&QueryId(1)).unwrap().nodes[0] = QueryNode {
        row_type: ROW,
        operator: Operator::Scan { relation: REL },
    };
    let query = plan.queries.get_mut(&QueryId(1)).unwrap();
    query.inputs = [ViewInput::Relation { relation: REL }].into();
    query.output.row_type = ROW;
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.row_type = ROW;
    view.inputs = query.inputs.clone();
    for (i, mode) in [
        (0, SubPlanMode::Once),
        (1, SubPlanMode::PerRow { query: QueryId(1) }),
    ] {
        let sub_plan = SubPlanUseId(i);
        plan.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                site: SiteId([i as u8; 32]),
                target: target.clone(),
                mode,
                bindings: Default::default(),
            },
        );
        let source = if i == 0 {
            Binding::Constant {
                constant: ConstantId(0),
            }
        } else {
            Binding::Column { field: KEY }
        };
        let node = TemplateNode::Application {
            sub_plan,
            bindings: [(InputId(1), source)].into(),
        };
        let template = plan.templates.get_mut(&TemplateId(i)).unwrap();
        template.holes.clear();
        template.root = if i == 0 {
            TemplateNode::Fragment {
                children: vec![node, template.root.clone()],
            }
        } else {
            node
        };
    }
    let verified = commonfabric_core_verify::verify_plan_with_imports(&plan, &[installed]).unwrap();
    let batch = Composition::default()
        .refresh(
            &Evaluator::new(
                &verified,
                &data,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            ),
            &request(&verified, viewer.clone()),
            &library,
            &mut labels,
            &mut Default::default(),
            65536,
        )
        .unwrap();
    owners.insert(None);
    let mounted = batch
        .commands
        .iter()
        .filter_map(|command| match command {
            Command::MountSlot {
                key:
                    ChildKey::Application {
                        owner, named: true, ..
                    },
                ..
            } => Some(*owner),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(mounted, owners);

    // The viewer may not read what the parts show. A part that fails uses up
    // the budget of the page as one that is drawn does.
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("another".into())]],
            integrity: vec![],
        })
        .unwrap();
    for (_, provider) in library.entries.values_mut() {
        provider.0.existence = secret.clone();
    }
    let mut draw = |fuel| {
        let mut counters = EvalCounters::default();
        let batch = Composition::default().refresh(
            &Evaluator::new(
                &verified,
                &data,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            ),
            &request(&verified, viewer.clone()),
            &library,
            &mut labels,
            &mut counters,
            fuel,
        );
        (batch, counters.fuel_used)
    };
    let (batch, used) = draw(65536);
    let failed = |command: &&Command| matches!(command, Command::Minimum { text: Some(_), .. });
    assert_eq!(batch.unwrap().commands.iter().filter(failed).count(), 3);
    assert!(matches!(draw(used - 1).0, Err(Refusal::Limit)));
}

#[test]
fn per_row_reference_resolves_the_owners_installed_plan_and_captures() {
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[6; 32]);
    let viewer = session(&labels, "reader", 0);
    let mut plan = parent();
    let mut data = world(&labels);
    let mut library = Library {
        entries: Default::default(),
        world: world(&labels),
        text: Datum::new(Value::Undefined, labels.public()),
    };
    let mut expected = BTreeMap::new();
    plan.types[MEMBER.0 as usize] = TypeDef::Reference {
        kind: RefKind::PatternRef {
            interface: CONTRACT,
        },
    };
    let instance = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Instance {
            interface: CONTRACT,
        },
    });
    for kind in 1..=2 {
        let use_id = SubPlanUseId(kind);
        let installed = child(kind as u8);
        let hash = installed.verified().hash();
        plan.sub_plans.insert(
            use_id,
            SubPlanUse {
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
                site: SiteId([kind as u8; 32]),
            },
        );
        let reference = Reference::Pattern {
            use_id,
            bindings: [(
                InputId(BOUND.0),
                Datum::new(Value::Int(kind.into()), labels.public()),
            )]
            .into(),
        };
        let key = insert_ordered(
            &mut data,
            ITEMS,
            &identity,
            &labels,
            kind.into(),
            [(KEY, Value::Reference(reference))],
        );
        expected.insert(key.id, hash);
        let provider = Provider(QueryOutput {
            existence: labels.public(),
            rows: vec![],
            cursors: Default::default(),
        });
        library
            .entries
            .insert(member(kind as u8), (installed, provider));
    }
    let sub_plan = SubPlanUseId(0);
    plan.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            target: SubPlanTarget::Reference {
                interface: CONTRACT,
            },
            mode: SubPlanMode::PerRow { query: QueryId(1) },
            bindings: Default::default(),
            site: SiteId([0; 32]),
        },
    );
    let mut consumer = plan.queries[&QueryId(1)].clone();
    consumer.nodes.push(QueryNode {
        row_type: instance,
        operator: Operator::PerRowRef {
            from: consumer.output.clone(),
            pattern: KEY,
            sub_plan,
        },
    });
    consumer.output = QueryEdge {
        node: NodeId(1),
        row_type: instance,
    };
    consumer.identity = ElementIdentity::Untraced;
    plan.queries.insert(QueryId(2), consumer);
    let item = plan.templates.get_mut(&TemplateId(1)).unwrap();
    item.holes.clear();
    item.root = TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    };
    let imports = library.entries.values().map(|(p, _)| p).collect::<Vec<_>>();
    let verified = commonfabric_core_verify::verify_plan_with_imports(&plan, &imports).unwrap();
    let batch = Composition::default()
        .refresh(
            &Evaluator::new(
                &verified,
                &data,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            ),
            &request(&verified, viewer.clone()),
            &library,
            &mut labels,
            &mut Default::default(),
            65536,
        )
        .unwrap();
    let mounted = batch
        .commands
        .iter()
        .filter_map(|command| match command {
            Command::MountSlot {
                key:
                    ChildKey::Application {
                        owner: Some(owner),
                        named: false,
                        ..
                    },
                plan,
                ..
            } => Some((*owner, *plan)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(mounted, expected);
}

#[test]
fn confirmed_child_gestures_address_the_library_and_settle_on_the_parent_subscription() {
    let mut child = fixture();
    child.header.lineage = LineageId([7; 32]);
    let TemplateNode::Element { events, .. } =
        &mut child.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    events.values_mut().next().unwrap().prediction = Prediction::ConfirmedOnly;
    let hash = executable_hash(&child).unwrap();
    let mut parent = fixture();
    let sub_plan = SubPlanUseId(0);
    parent.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            site: SiteId([3; 32]),
            mode: SubPlanMode::Once,
            target: SubPlanTarget::Plan { hash },
            bindings: Default::default(),
        },
    );
    let root = parent.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    parent.handlers.get_mut(&HANDLER).unwrap().bound = false;
    root.root = TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    };
    let mut first = baseline(&parent);
    first
        .policy
        .targets
        .insert(hash, Id::from_bytes([0x57; 32]));
    first.plans.push(PlanBytes {
        hash,
        bytes: encode_executable(&child).unwrap(),
    });
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let batch = core.tick_composed(0.).unwrap();
    let instance = batch
        .children
        .iter()
        .find_map(|command| match command {
            Command::MountSlot { instance, plan, .. } if *plan == hash => Some(*instance),
            _ => None,
        })
        .unwrap();
    let submission = core.submit(click(instance), 1.).unwrap();
    assert!(submission.children.is_empty());
    let event = submission.event.unwrap();
    assert_eq!(event.subscription, 1);
    assert_eq!(event.space, vec![1]);
    assert_eq!(event.instance, [0x57; 32]);
    assert_eq!(event.plan, hash);
    assert_eq!(event.handler, HANDLER);
    assert_eq!(*event.arguments[&KEY.0].value, Value::Int(7));
    assert!(event.target.is_none());
    core.frame(settled(2, event.id.clone(), Outcome::Busy))
        .unwrap();
    core.frame(settled(3, event.id.clone(), Outcome::Committed))
        .unwrap();
    assert!(core.tick_composed(2.).unwrap().children.is_empty());
    let second = core.submit(click(instance), 3.).unwrap().event.unwrap();
    assert_ne!(event.id, second.id);
    let mut frame = settled(4, second.id.clone(), refusal_outcome());
    // A repeated outcome for a settled event cannot cancel a later gesture.
    frame
        .settlements
        .extend(settled(4, event.id, refusal_outcome()).settlements);
    core.frame(frame).unwrap();
    assert_eq!(core.cancellations().collect::<Vec<_>>(), [second.id]);
}

#[test]
fn local_child_gesture_checks_the_ancestor_selector_before_repaint() {
    let mut child = fixture();
    child.header.lineage = LineageId([7; 32]);
    scan_template(&mut child, REL, ROW).prediction = Prediction::ConfirmedOnly;
    let hash = executable_hash(&child).unwrap();
    let mut parent = parent();
    parent.types[MEMBER.0 as usize] = TypeDef::Bool;
    let root = parent.templates.remove(&TemplateId(1)).unwrap();
    parent.templates.insert(TemplateId(0), root);
    parent.templates.insert(
        TemplateId(2),
        TemplateDef {
            view: VIEW,
            root: TemplateNode::Fragment { children: vec![] },
            holes: Default::default(),
        },
    );
    let nested = application(&mut parent, hash);
    let sibling = application(&mut parent, hash);
    parent.templates.insert(
        TemplateId(1),
        TemplateDef {
            view: VIEW,
            root: nested,
            holes: Default::default(),
        },
    );
    parent.templates.get_mut(&TemplateId(0)).unwrap().root = TemplateNode::Fragment {
        children: vec![
            TemplateNode::Region {
                selector: HoleId(0),
                arms: [(1, TemplateId(1)), (0, TemplateId(2))].into(),
                default: None,
            },
            sibling,
        ],
    };
    let mut first = baseline(&parent);
    first.rows[0].relation = ITEMS;
    first.rows[0]
        .row
        .fields
        .insert(KEY.0, commonfabric_core_store::schema::Value::Bool(true));
    first.rows[0].row.field_labels.insert(KEY.0, 1);
    first
        .policy
        .targets
        .insert(hash, Id::from_bytes([0x57; 32]));
    first.plans.push(PlanBytes {
        hash,
        bytes: encode_executable(&child).unwrap(),
    });
    let mut core = BrowserCore::default();
    core.first_with_labels(
        first,
        vec![(
            1,
            Label {
                confidentiality: vec![vec![Atom::Expires(2)]],
                ..Default::default()
            },
        )],
    )
    .unwrap();
    let before = core.tick_composed(2000.).unwrap();
    let mut instances = [None; 2];
    for command in before.children {
        if let Command::MountSlot {
            instance, parent, ..
        } = command
        {
            instances[usize::from(matches!(parent.instance, InstanceRef::Region(..)))] =
                Some(instance);
        }
    }
    let [sibling, nested] = instances.map(Option::unwrap);
    // That the nested button is there tells what the selector is.
    let limit = vec![Atom::Expires(2)];
    for (instance, limited) in [(nested, true), (sibling, false)] {
        let event = core.submit(click(instance), 2000.).unwrap().event.unwrap();
        let control = event.provenance.control.unwrap();
        // A child with an instance of its own is a root and no part of a path.
        assert_eq!((control.plan, &control.instance), (hash, &event.instance));
        assert_eq!(event.instance, [0x57; 32]);
        assert!(control.path.is_empty());
        let editor = core.locate(&InstanceRef::Explicit(instance)).unwrap();
        assert_eq!(
            (editor.instance, editor.path),
            (&event.instance[..], &[][..])
        );
        assert_eq!(event.provenance.trigger.contains(&limit), limited);
    }
    assert!(matches!(
        core.submit_with(click(nested), 3000., |_| -> Result<(), Refusal> {
            panic!("published an expired gesture")
        }),
        Err(Refusal::Refused)
    ));
    let event = core.submit(click(sibling), 3000.).unwrap().event.unwrap();
    assert_eq!(event.plan, hash);
    assert_eq!(*event.arguments[&KEY.0].value, Value::Int(7));
}

#[test]
fn members_binding_mounts_heterogeneous_instances_and_a_minimum() {
    let mut plan = parent();
    let ty = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::Members {
                interface: CONTRACT,
            },
        },
    );
    plan.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    let mut body = PureBody::new(vec![MEMBER]);
    let row = body.add(
        ITEM,
        Operation::RecordNew {
            fields: vec![RecordEntry {
                field: KEY.0,
                value: ValueId(0),
            }],
        },
    );
    let function = body.finish(&mut plan, ITEM, row);
    let query = plan.queries.get_mut(&QueryId(1)).unwrap();
    query.nodes = vec![
        QueryNode {
            row_type: MEMBER,
            operator: Operator::Input {
                input: INPUT,
                arguments: Default::default(),
            },
        },
        QueryNode {
            row_type: ITEM,
            operator: Operator::Map {
                from: edge(0, MEMBER),
                function,
                sub_key: None,
            },
        },
    ];
    query.inputs = [ViewInput::Binding { input: INPUT }].into();
    query.output = edge(1, ITEM);
    plan.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let mut entries = BTreeMap::new();
    let mut rows = vec![];
    for kind in 1..=3 {
        let id = member(kind);
        rows.push(OutputRow {
            id,
            record: Datum::new(Value::Reference(Reference::Handle(id)), labels.public()),
            order: std::rc::Rc::new(QueryOrder::Ordinal(kind.into())),
        });
        entries.insert(
            id,
            (
                child(kind),
                Provider(QueryOutput {
                    rows: vec![],
                    existence: labels.public(),
                    cursors: Default::default(),
                }),
            ),
        );
    }
    let library = Library {
        entries,
        world: world(&labels),
        text: Datum::new(Value::Text("fallback".into()), labels.public()),
    };
    let batch = Composition::default()
        .refresh(
            &Evaluator::new(
                &verified,
                &world(&labels),
                &viewer,
                &SpaceIdentity::new(&[6; 32]),
                &[(INPUT, rows)].into(),
                &Default::default(),
            ),
            &request(&verified, viewer.clone()),
            &library,
            &mut labels,
            &mut Default::default(),
            65536,
        )
        .unwrap();
    assert_eq!(
        batch
            .commands
            .iter()
            .filter(|c| matches!(c, Command::MountSlot { .. }))
            .count(),
        2
    );
    assert!(batch.commands.iter().any(
        |c| matches!(c, Command::Minimum { text: Some(value), .. } if *value == library.text)
    ));
}

#[test]
fn member_send_resolves_the_bound_provider_export_across_distinct_verb_ids() {
    use commonfabric_core_exec::{members::Member, runtime::Change};
    let mut plan = parent();
    let verb = VerbId(44);
    let declared = ContractVerb {
        name: name("add"),
        argument_row_type: ROW,
        result: UNIT,
        caller_requirements: None,
    };
    plan.interface
        .requires
        .get_mut(&CONTRACT)
        .unwrap()
        .verbs
        .insert(verb, declared.clone());
    plan.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: MEMBER,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    let mut f = plan.functions[1].clone();
    let mut h = plan.handlers[&HANDLER].clone();
    h.exported_verb = None;
    h.bound = false;
    h.function = FunctionId(plan.functions.len() as u32);
    h.state.insert(ParameterId(1), INPUT);
    f.signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![ROW, MEMBER],
            result: UNIT,
        },
    );
    f.body.parameters = vec![ROW, MEMBER];
    f.body.instructions = vec![instruction(
        None,
        Operation::SendMember {
            member: ValueId(1),
            interface: CONTRACT,
            verb,
            event: ValueId(0),
        },
    )];
    f.effects = Default::default();
    f.effects.sends.insert(EventTarget::Member {
        interface: CONTRACT,
        verb,
    });
    h.effects = f.effects.clone();
    plan.functions.push(f);
    let sender = HandlerId(1);
    plan.handlers.insert(sender, h);
    let reader = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut data = world(&labels);
    let event = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(42), labels.public()))].into()),
        labels.public(),
    );
    let args = vec![
        event,
        Datum::new(
            Value::Reference(Reference::Handle(member(2))),
            labels.public(),
        ),
    ];
    let send = |data: &World, labels: &mut LabelDictionary| {
        Evaluator::new(
            &reader,
            data,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .handler(sender, args.clone(), 1, labels, 65536)
    };
    assert!(send(&data, &mut labels).is_err());
    data.destinations.insert(
        Destination::Member(CONTRACT, verb),
        WritePolicy {
            ceiling: labels.public(),
            integrity: None,
        },
    );
    let staged = send(&data, &mut labels).unwrap();
    let mut implementation = child(2).verified().executable().clone();
    implementation
        .interface
        .provides
        .get_mut(&CONTRACT)
        .unwrap()
        .verbs
        .insert(VerbId(5), declared);
    let provider = verify_plan(&implementation).unwrap();
    let binding = Member {
        instance: member(2),
        plan: provider.hash(),
    };
    let (handler, arg) = binding
        .resolve_send(&reader, &provider, &staged[0], &mut labels)
        .unwrap();
    assert_eq!(handler, HANDLER);
    let changes = Evaluator::new(
        &provider,
        &data,
        &viewer,
        &identity,
        &Default::default(),
        &Default::default(),
    )
    .handler(handler, vec![arg], 2, &mut labels, 65536)
    .unwrap();
    assert!(
        matches!(&changes[0].change,Change::Create(_,row) if *row.fields[&KEY].value==Value::Int(42))
    );
    for wrong in [
        Member {
            instance: member(1),
            ..binding
        },
        Member {
            plan: reader.hash(),
            ..binding
        },
    ] {
        assert_eq!(
            wrong.resolve_send(&reader, &provider, &staged[0], &mut labels),
            Err(Refusal::Refused)
        );
    }
}

#[derive(Clone, Copy)]
enum Selection {
    Region,
    /// Both arms hold the same application, and the default outlives the selector.
    RegionArms,
    /// The same, with a row that selects the other arm and does not expire.
    OtherArm,
    RegionList,
    Member,
    Forwarded,
    Dynamic,
}

fn application(plan: &mut ExecutablePlan, hash: PlanHash) -> TemplateNode {
    let sub_plan = SubPlanUseId(plan.sub_plans.len() as u32);
    plan.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            site: SiteId([10 + sub_plan.0 as u8; 32]),
            mode: SubPlanMode::Once,
            target: SubPlanTarget::Plan { hash },
            bindings: Default::default(),
        },
    );
    TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    }
}

// The view and the scalar export remain public after the selecting
// column expires. Both use the same independently readable provider.
fn public_provider() -> ExecutablePlan {
    let mut leaf = fixture();
    leaf.header.lineage = LineageId([7; 32]);
    let text = plan_type(&mut leaf, TypeDef::String);
    let row = plan_type(
        &mut leaf,
        TypeDef::Row {
            fields: [(KEY, field(text))].into(),
        },
    );
    let mut items = leaf.relations[&REL].clone();
    items.row_type = row;
    items.fields.get_mut(&KEY).unwrap().ty = field(text);
    leaf.relations.insert(ITEMS, items);
    scan_template(&mut leaf, ITEMS, row).prediction = Prediction::ConfirmedOnly;
    leaf.templates
        .get_mut(&TemplateId(0))
        .unwrap()
        .holes
        .get_mut(&HoleId(0))
        .unwrap()
        .ty = text;
    leaf.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: name("title"),
            row_type: row,
            label: LabelExpr::Dynamic,
            fields: [(
                ExportFieldId(1),
                ExportField {
                    name: name("title"),
                    field: KEY,
                    ty: field(text),
                },
            )]
            .into(),
        },
    );
    leaf
}

fn nested_delivery(selection: Selection) -> First {
    nested_delivery_with_host(selection, parent())
}

fn nested_delivery_with_host(selection: Selection, mut host: ExecutablePlan) -> First {
    use commonfabric_core_store::schema::Value as Stored;
    let mut leaf = public_provider();
    host.header.lineage = LineageId([8; 32]);
    let mut item = host.templates.remove(&TemplateId(1)).unwrap();
    let mut owner = TemplateId(0);
    let value = match selection {
        Selection::Member => Stored::Ref([4; 32]),
        Selection::Region | Selection::RegionArms | Selection::OtherArm | Selection::RegionList => {
            host.types[MEMBER.0 as usize] = TypeDef::Bool;
            owner = TemplateId(1);
            let root = application(&mut host, executable_hash(&leaf).unwrap());
            let swap = matches!(selection, Selection::RegionArms | Selection::OtherArm);
            let children = if swap { vec![root.clone()] } else { vec![] };
            host.templates.insert(
                owner,
                TemplateDef {
                    view: VIEW,
                    root,
                    holes: Default::default(),
                },
            );
            host.templates.insert(
                TemplateId(2),
                TemplateDef {
                    view: VIEW,
                    root: TemplateNode::Fragment { children },
                    holes: Default::default(),
                },
            );
            item.root = TemplateNode::Region {
                selector: HoleId(0),
                arms: [(1, owner), (0, TemplateId(2))].into(),
                default: swap.then_some(TemplateId(2)),
            };
            if matches!(selection, Selection::RegionList) {
                host.constants[0] = Constant::Value {
                    ty: INT,
                    value: Literal::Int { value: 1 },
                };
                let mut list = host.templates[&TemplateId(0)].root.clone();
                let TemplateNode::List { item, .. } = &mut list else {
                    unreachable!()
                };
                *item = TemplateId(3);
                let application =
                    std::mem::replace(&mut host.templates.get_mut(&owner).unwrap().root, list);
                owner = TemplateId(3);
                host.templates.insert(
                    owner,
                    TemplateDef {
                        view: VIEW,
                        root: application,
                        holes: Default::default(),
                    },
                );
            }
            Stored::Bool(!matches!(selection, Selection::OtherArm))
        }
        Selection::Forwarded => {
            host.types[MEMBER.0 as usize] = TypeDef::Bool;
            let ty = plan_type(&mut leaf, TypeDef::Bool);
            leaf.inputs.insert(
                INPUT,
                InputDef {
                    wish: None,
                    scope: None,
                    ty,
                    kind: InputKind::Value,
                    default: None,
                    requires_integrity: None,
                },
            );
            item.holes.clear();
            item.root = application(&mut host, executable_hash(&leaf).unwrap());
            let TemplateNode::Application { bindings, .. } = &mut item.root else {
                unreachable!()
            };
            bindings.insert(INPUT, Binding::Column { field: KEY });
            Stored::Bool(true)
        }
        Selection::Dynamic => {
            host.types[MEMBER.0 as usize] = TypeDef::Reference {
                kind: RefKind::PatternRef {
                    interface: CONTRACT,
                },
            };
            let mut body = PureBody::new(vec![ITEM]);
            let reference = body.add(
                MEMBER,
                Operation::RowGet {
                    row: ValueId(0),
                    field: KEY,
                },
            );
            let row = body.add(
                ITEM,
                Operation::RecordNew {
                    fields: vec![RecordEntry {
                        field: KEY.0,
                        value: reference,
                    }],
                },
            );
            let function = body.finish(&mut host, ITEM, row);
            let reads = &mut host.functions[function.0 as usize].effects.reads;
            reads.relations.insert(ITEMS);
            reads.fields.insert(FieldUse {
                relation: ITEMS,
                field: KEY,
            });
            let query = QueryId(1);
            let q = host.queries.get_mut(&query).unwrap();
            q.nodes.push(QueryNode {
                row_type: ITEM,
                operator: Operator::Project {
                    from: edge(0, ITEM),
                    sources: vec![],
                    arguments: vec![],
                    function,
                    filter: false,
                    first: false,
                },
            });
            q.output = edge(1, ITEM);
            let mut children = vec![];
            for index in 0..2 {
                let sub_plan = SubPlanUseId(index);
                host.sub_plans.insert(
                    sub_plan,
                    SubPlanUse {
                        site: SiteId([5 + index as u8; 32]),
                        mode: SubPlanMode::PerRow { query },
                        target: SubPlanTarget::Reference {
                            interface: CONTRACT,
                        },
                        bindings: Default::default(),
                    },
                );
                host.interface
                    .ref_sites
                    .insert(sub_plan, Binding::Column { field: KEY });
                children.push(TemplateNode::Application {
                    sub_plan,
                    bindings: Default::default(),
                });
            }
            host.interface
                .ref_outputs
                .insert(SubPlanUseId(1), ExportFieldId(1));
            item.holes.clear();
            item.root = TemplateNode::Fragment { children };
            Stored::Opaque(2u32.to_le_bytes().to_vec())
        }
    };
    host.templates.insert(TemplateId(0), item);
    let mut root = fixture();
    scan_template(&mut root, REL, ROW);
    let host_hash = executable_hash(&host).unwrap();
    let leaf_hash = executable_hash(&leaf).unwrap();
    let apps = [
        application(&mut root, host_hash),
        application(&mut root, leaf_hash),
    ];
    let TemplateNode::Element { children, .. } =
        &mut root.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    children.extend(apps);
    let mut first = baseline(&root);
    for plan in [&host, &leaf] {
        first.plans.push(PlanBytes {
            hash: executable_hash(plan).unwrap(),
            bytes: encode_executable(plan).unwrap(),
        });
    }
    let mount = |parent, template, slot, plan, value, label| {
        let mut output = views::Output::default();
        output.rows.push(views::Row {
            id: Id::from_bytes([3; 32]),
            label: Label::default(),
            fields: [(
                KEY.0,
                views::Field {
                    wrapped: false,
                    reason: None,
                    value: Some(value),
                    labels: vec![label],
                    references: Default::default(),
                },
            )]
            .into(),
        });
        let mut image: views::Image = [((VIEW, 0), output.clone())].into();
        if matches!(selection, Selection::RegionList) && plan == host_hash {
            output.rows[0].id = Id::from_bytes([5; 32]);
            image.insert((VIEW, 1), output);
        }
        views::Mount {
            parent,
            template,
            row: Id::from_bytes([if parent == 0 { 1 } else { 3 }; 32]),
            slot,
            instance: Id::from_bytes([4; 32]),
            plan,
            view: VIEW,
            changes: views::diff(&Default::default(), &image).into(),
        }
    };
    let expires = match selection {
        Selection::OtherArm => Label::default(),
        _ => Label {
            confidentiality: vec![vec![Atom::Expires(2)]],
            ..Default::default()
        },
    };
    let public = |parent, template, slot| {
        mount(
            parent,
            template,
            slot,
            leaf_hash,
            Stored::Text(b"public".to_vec()),
            Label::default(),
        )
    };
    let mut mounts = vec![
        mount(0, TemplateId(0), 0, host_hash, value, expires),
        public(1, owner, 0),
        public(0, TemplateId(0), 1),
    ];
    if matches!(selection, Selection::Dynamic) {
        mounts.push(public(1, owner, 1));
    }
    if matches!(selection, Selection::RegionList) {
        mounts[1].row = Id::from_bytes([5; 32]);
    }
    first.policy.mounts = Some(mounts);
    first
}

#[test]
fn a_painted_template_is_located_below_the_patterns_of_its_own_instance() {
    let step = |row, slot| Step {
        template: TemplateId(0),
        row: Id::from_bytes([row; 32]),
        slot,
    };
    // The page applies two patterns. The first one contains a third view: a
    // pattern that it applies, or an instance that it shows.
    for (selection, inner) in [
        (Selection::Forwarded, vec![step(1, 0), step(3, 0)]),
        (Selection::Member, vec![]),
    ] {
        let mut core = BrowserCore::default();
        core.first(nested_delivery(selection)).unwrap();
        let batch = core.tick_composed(0.).unwrap();
        let located = |painted: u32| {
            let place = core.locate(&InstanceRef::Explicit(painted)).unwrap();
            assert_eq!((place.subscription, place.view), (1, VIEW));
            (place.instance.to_vec(), place.path.to_vec(), place.row)
        };
        let page = batch.roots.changes.iter().find_map(|change| match change {
            Change::Mount {
                instance,
                parent: commonfabric_core_exec::render::Parent::Root(1),
                ..
            } => Some(*instance),
            _ => None,
        });
        let (_, path, row) = located(page.unwrap());
        assert_eq!((path, row), (vec![], Some(Id::from_bytes([1; 32]))));
        let shown: Vec<_> = (batch.children.iter())
            .filter_map(|command| match command {
                Command::MountSlot { instance, step, .. } => {
                    let place = located(*instance);
                    assert_eq!(step.as_ref(), place.1.last());
                    Some(place)
                }
                _ => None,
            })
            .collect();
        let row = Some(Id::from_bytes([3; 32]));
        let expected =
            [vec![step(1, 0)], inner, vec![step(1, 1)]].map(|path| (vec![4; 32], path, row));
        assert_eq!(shown, expected);
        assert_eq!(core.locate(&InstanceRef::Explicit(u32::MAX)), None);
    }
}

#[test]
fn a_new_owner_of_the_same_slot_replaces_the_path_of_the_control() {
    let mut first = nested_delivery(Selection::Forwarded);
    let mut core = BrowserCore::default();
    core.first(first.clone()).unwrap();
    let controls = |batch: Vec<Command>| {
        batch
            .into_iter()
            .filter_map(|command| match command {
                Command::MountSlot { instance, .. } => Some(InstanceRef::Explicit(instance)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let before = controls(core.tick_composed(0.).unwrap().children);
    first.sequence = 2;
    first.request_id = 2;
    first.space_position = 2;
    first.rows[0].row.id = [6; 32];
    for mount in first.policy.mounts.as_mut().unwrap() {
        if mount.parent == 0 {
            mount.row = Id::from_bytes([6; 32]);
        }
    }
    core.first(first).unwrap();
    let after = controls(core.tick_composed(1.).unwrap().children);
    assert_eq!(after.len(), 3);
    for target in before {
        assert!(core.locate(&target).is_none());
    }
    for target in after {
        let place = core.locate(&target).unwrap();
        assert_eq!(place.path[0].row, Id::from_bytes([6; 32]));
    }
}

#[test]
fn a_child_that_is_installed_on_its_own_is_located_in_its_own_instance() {
    let mut first = nested_delivery(Selection::Forwarded);
    let child = first.policy.mounts.as_ref().unwrap()[1].plan;
    first.policy.targets.insert(child, Id::from_bytes([9; 32]));
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let batch = core.tick_composed(0.).unwrap();
    let shown: Vec<_> = (batch.children.iter())
        .filter_map(|command| match command {
            Command::MountSlot { instance, .. } => {
                let place = core.locate(&InstanceRef::Explicit(*instance)).unwrap();
                Some((place.plan == child, place.instance[0], place.path.len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(shown, [(false, 4, 1), (true, 9, 0), (true, 9, 0)]);
}

/// T-CLIENT-40. The text stands in the slot only while no window does.
#[test]
fn a_member_without_a_window_shows_a_text_until_it_has_one() {
    // The second window shows a member, the third one a part of the page.
    for window in [1, 2] {
        shows_a_text_without(window);
    }
}

fn shows_a_text_without(window: usize) {
    let mut first = nested_delivery(Selection::Member);
    let drawn = first.policy.clone();
    let place = first.policy.mounts.as_mut().unwrap().remove(window);
    first.policy.undrawn.push(views::Undrawn {
        parent: place.parent,
        template: place.template,
        row: place.row,
        slot: place.slot,
    });
    let missing = first.policy.clone();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let children = core.tick_composed(0.).unwrap().children;
    let texts = children.iter().filter_map(|command| match command {
        Command::Minimum { parent, text } => Some((parent.clone(), text.clone().unwrap())),
        _ => None,
    });
    let [(slot, text)] = &texts.collect::<Vec<_>>()[..] else {
        panic!("{children:?}")
    };
    assert_eq!(
        *text.value,
        Value::Text("This page does not exist, or you cannot open it.".into())
    );

    let mut show = |sequence, policy: &BrowserPolicy| {
        let delta = ConfirmedDelta {
            subscription: 1,
            window: None,
            request_id: None,
            policy: Some(policy.clone()),
            space_position: sequence,
            user_position: None,
            edits: vec![],
            session: vec![],
        };
        let frame = Frame {
            sequence,
            plans: vec![],
            settlements: vec![],
            deltas: vec![delta],
        };
        core.frame(frame).unwrap();
        core.tick_composed(sequence as f64).unwrap().children
    };
    // An unchanged text is not written again.
    assert_eq!(show(2, &missing), []);
    let children = show(3, &drawn);
    let [
        Command::Minimum { parent, text: None },
        Command::MountSlot { parent: filled, .. },
        ..,
    ] = &children[..]
    else {
        panic!("{children:?}")
    };
    assert_eq!((parent, filled), (slot, slot));
    let children = show(4, &missing);
    let [
        Command::Render(Change::Unmount { .. }),
        Command::Minimum {
            parent,
            text: Some(_),
        },
    ] = &children[..]
    else {
        panic!("{children:?}")
    };
    assert_eq!(parent, slot);
}

/// The text in the slot of a reference goes with the reference, also where the
/// reference is one to a pattern.
#[test]
fn a_reference_that_expires_takes_the_text_of_its_slot_along() {
    for selection in [Selection::Member, Selection::Dynamic] {
        let mut first = nested_delivery(selection);
        let window = first.policy.mounts.as_mut().unwrap().remove(1);
        first.policy.undrawn.push(views::Undrawn {
            parent: window.parent,
            template: window.template,
            row: window.row,
            slot: window.slot,
        });
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let shown = core.tick_composed(2000.).unwrap().children;
        let text = Value::Text("This page does not exist, or you cannot open it.".into());
        let slot = shown.iter().find_map(|command| match command {
            Command::Minimum {
                parent,
                text: Some(shown),
            } if *shown.value == text => Some(parent),
            _ => None,
        });
        let slot = slot.expect("the text of the slot");
        let after = core.tick_composed(3000.).unwrap().children;
        assert!(
            after.iter().any(|command| matches!(
                command,
                Command::Minimum { parent, text: None } if parent == slot
            )),
            "{after:?}"
        );
    }
}

#[test]
fn removing_a_provider_also_disposes_its_scalar_slots() {
    let mut first = nested_delivery(Selection::Dynamic);
    let host = &mut first.policy.mounts.as_mut().unwrap()[0];
    for edit in std::sync::Arc::make_mut(&mut host.changes)
        .values_mut()
        .flatten()
    {
        if let views::Edit::Update { label, .. } = edit {
            *label = Some(Label {
                confidentiality: vec![vec![Atom::Expires(1)]],
                ..Default::default()
            });
        }
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let before = core.tick_composed(1000.).unwrap();
    assert!(
        before
            .children
            .iter()
            .any(|c| matches!(c, Command::Minimum { text: Some(_), .. }))
    );
    let after = core.tick_composed(2000.).unwrap();
    assert!(matches!(
        after.children.as_slice(),
        [Command::Render(Change::Unmount { .. })]
    ));
}

#[test]
fn expired_list_owner_still_requires_the_application_plan() {
    let mut first = nested_delivery(Selection::RegionList);
    let mounts = first.policy.mounts.as_mut().unwrap();
    mounts[1].plan = mounts[0].plan;
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    assert_eq!(core.tick_composed(3000.).err(), Some(Refusal::Refused));
}

#[test]
fn expired_list_owner_must_be_inside_the_list_window() {
    let mut first = nested_delivery(Selection::RegionList);
    let changes = std::sync::Arc::make_mut(&mut first.policy.mounts.as_mut().unwrap()[0].changes);
    // The second subscription row falls outside the one-item list.
    let extra = changes.remove(&(VIEW, 1)).unwrap();
    let rows = changes.get_mut(&(VIEW, 0)).unwrap();
    for mut edit in extra {
        if let views::Edit::Place { at, .. } = &mut edit {
            *at = 1;
        }
        rows.push(edit);
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    assert_eq!(core.tick_composed(3000.).err(), Some(Refusal::Refused));
}

#[test]
fn nested_list_window_ignores_an_unrelated_input_after_selector_expiry() {
    let mut host = parent();
    host.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let view = host.views.get_mut(&VIEW).unwrap();
    let query = host.queries.get_mut(&view.query).unwrap();
    query.parameters.push(Parameter {
        id: ParameterId(0),
        ty: INT,
        source: ParameterSource::Input { input: INPUT },
    });
    query.inputs.insert(ViewInput::Binding { input: INPUT });
    view.inputs = query.inputs.clone();
    let first = nested_delivery_with_host(Selection::RegionList, host);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    core.tick_composed(3000.).unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn visible_explicit_window_respects_the_second_caller_argument() {
    let mut plan = parent();
    let query = plan.queries.get_mut(&plan.views[&VIEW].query).unwrap();
    query.parameters = [0, 1]
        .map(|id| Parameter {
            id: ParameterId(id),
            ty: INT,
            source: ParameterSource::Caller,
        })
        .into();
    let TemplateNode::List { window, .. } =
        &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    window.count = QueryArgument::Parameter { id: ParameterId(1) };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let row = |id| views::Row {
        id: member(id),
        label: Label::default(),
        fields: [(
            KEY.0,
            views::Field {
                wrapped: false,
                reason: None,
                value: Some(commonfabric_core_store::schema::Value::Ref([id; 32])),
                labels: vec![Label::default()],
                references: Default::default(),
            },
        )]
        .into(),
    };
    let mut image = views::Image::new();
    image.entry((VIEW, 0)).or_default().rows.push(row(1));
    image.entry((VIEW, 1)).or_default().rows = vec![row(2), row(3)];
    let mut request = baseline(&plan).subscription;
    let mut owners = |count| {
        request.params = vec![Literal::Int { value: 2 }, Literal::Int { value: count }];
        projected::owners(
            &Evaluator::new(
                &verified,
                &World::default(),
                &viewer,
                &SpaceIdentity::new(&[6; 32]),
                &Default::default(),
                &Default::default(),
            ),
            &request,
            viewer.clearance().clone(),
            &image,
            &mut labels,
        )
    };
    assert_eq!(owners(2).unwrap().len(), 2);
    assert_eq!(owners(1).err(), Some(Refusal::Refused));
}

#[test]
fn expired_list_owner_is_refused_in_an_oversized_explicit_window() {
    let mut first = nested_delivery(Selection::RegionList);
    let changes = std::sync::Arc::make_mut(&mut first.policy.mounts.as_mut().unwrap()[0].changes);
    // Placing row 3 first pushes the nested owner, row 5, past the limit.
    let subscription = changes[&(VIEW, 0)].clone();
    changes.get_mut(&(VIEW, 1)).unwrap().extend(subscription);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    assert_eq!(core.tick_composed(3000.).err(), Some(Refusal::Refused));
}

#[test]
fn malformed_nested_mounts_are_refused() {
    for (selection, expected) in [
        (Selection::Region, Refusal::Missing),
        (Selection::RegionList, Refusal::Missing),
        (Selection::Member, Refusal::Refused),
        (Selection::Forwarded, Refusal::Missing),
        (Selection::Dynamic, Refusal::Missing),
    ] {
        let mut first = nested_delivery(selection);
        let mount = &mut first.policy.mounts.as_mut().unwrap()[1];
        match selection {
            Selection::Region
            | Selection::RegionArms
            | Selection::OtherArm
            | Selection::RegionList => mount.row = Id::from_bytes([9; 32]),
            Selection::Member => mount.instance = Id::from_bytes([9; 32]),
            Selection::Forwarded => mount.parent = 2,
            Selection::Dynamic => mount.slot = 2,
        }
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let now = if matches!(selection, Selection::RegionList) {
            3000.
        } else {
            2000.
        };
        assert_eq!(core.tick_composed(now).err(), Some(expected));
    }
}

#[test]
fn a_child_in_an_arm_that_its_row_does_not_select_is_refused() {
    let mut first = nested_delivery(Selection::RegionArms);
    first.policy.mounts.as_mut().unwrap()[1].template = TemplateId(2);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    assert_eq!(core.tick_composed(2000.).err(), Some(Refusal::Missing));
}

fn nested_expiry(selection: Selection) {
    check_nested_expiry(selection, nested_delivery(selection));
}

#[test]
fn nested_expiry_uses_the_subscription_when_the_list_window_is_absent() {
    let mut first = nested_delivery(Selection::RegionList);
    let mounts = first.policy.mounts.as_mut().unwrap();
    std::sync::Arc::make_mut(&mut mounts[0].changes).remove(&(VIEW, 1));
    mounts[1].row = Id::from_bytes([3; 32]);
    check_nested_expiry(Selection::RegionList, first);
}

fn check_nested_expiry(selection: Selection, first: First) {
    let leaf_hash = first.policy.mounts.as_ref().unwrap()[1].plan;
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let before = core.tick_composed(2000.).unwrap();
    let mounted = before
        .children
        .iter()
        .filter_map(|c| match c {
            Command::MountSlot { instance, plan, .. } if *plan == leaf_hash => Some(*instance),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [nested, sibling] = mounted[..] else {
        panic!("{mounted:?}")
    };
    if matches!(selection, Selection::Forwarded) {
        // The child stays without the value that it was given (VIEW-83).
        let after = core.submit(click(nested), 3000.).unwrap();
        assert!(after.children.is_empty(), "{:?}", after.children);
        return;
    }
    assert_eq!(
        core.submit(click(nested), 3000.).err(),
        Some(Refusal::Refused)
    );
    let after = core.submit(click(sibling), 3000.).unwrap();
    assert_eq!(after.event.unwrap().subscription, 1);
    assert!(after.children.iter().any(|c| match selection {
        // Clearing the region also unmounts all its slots.
        Selection::Region | Selection::RegionList => matches!(c, Command::Render(Change::SetRegion {arm: None, ..})),
        _ => matches!(c, Command::Render(Change::Unmount {instance:InstanceRef::Explicit(id)}) if *id==nested),
    }));
    if matches!(selection, Selection::Dynamic) {
        assert!(
            before
                .children
                .iter()
                .any(|c| matches!(c, Command::Minimum { text: Some(_), .. }))
        );
        assert!(
            after
                .children
                .iter()
                .any(|c| matches!(c, Command::Minimum { text: None, .. }))
        );
    }
    assert_gone(&mut core, nested, 3000.);
    assert!(core.tick_composed(4000.).unwrap().children.is_empty());
}

#[test]
fn nested_expiry_of_region_selector() {
    nested_expiry(Selection::Region);
}

/// Paints both sides of a region's change to an arm at the same address.
/// Returns the leaf mounted before it and the commands that follow.
fn replaced_arm(first: First, next: Option<First>) -> (u32, PlanHash, Vec<Command>) {
    let leaf = first.policy.mounts.as_ref().unwrap()[1].plan;
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let before = core.tick_composed(2000.).unwrap();
    let nested = before
        .children
        .iter()
        .find_map(|c| match c {
            Command::MountSlot {
                instance,
                plan,
                parent,
                ..
            } if *plan == leaf && matches!(parent.instance, InstanceRef::Region(..)) => {
                Some(*instance)
            }
            _ => None,
        })
        .unwrap();
    // `false` selects the other arm. A selector that expired selects none.
    let other = next.is_some().then_some(0);
    if let Some(next) = next {
        core.first(next).unwrap();
    }
    let after = core.tick_composed(3000.).unwrap().children;
    assert!(
        after
            .iter()
            .any(|c| matches!(c, Command::Render(Change::SetRegion { arm, .. }) if *arm == other)),
        "{after:?}"
    );
    (nested, leaf, after)
}

#[test]
fn replacing_a_region_arm_disposes_its_slots() {
    let (nested, _, after) = replaced_arm(nested_delivery(Selection::RegionArms), None);
    // `SetRegion` removes the arm and the views in its slots.
    assert!(!after.iter().any(|c| matches!(
        c,
        Command::Render(Change::Unmount { instance: InstanceRef::Explicit(id) }) if *id == nested
    )));
}

#[test]
fn replacing_a_region_arm_mounts_the_same_view_in_the_new_arm() {
    let mut next = nested_delivery(Selection::OtherArm);
    next.sequence += 1;
    next.request_id += 1;
    next.policy.mounts.as_mut().unwrap()[1].template = TemplateId(2);
    let (nested, leaf, after) = replaced_arm(nested_delivery(Selection::RegionArms), Some(next));
    let mounted = after
        .iter()
        .filter_map(|c| match c {
            Command::MountSlot { instance, plan, .. } if *plan == leaf => Some(*instance),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(matches!(mounted[..], [id] if id != nested), "{after:?}");
}

#[test]
fn nested_list_ignores_the_root_room_with_the_same_query_id() {
    let mut first = nested_delivery(Selection::RegionList);
    let mut root = decode_executable(&first.plans[0].bytes).unwrap();
    // Only the root has this room. Expiry walks the host's hidden list,
    // whose query number coincides with the guarded root query.
    let relation = RelationId(2);
    let mut room = root.relations[&REL].clone();
    room.scope = Scope::PerSession;
    let column = room.fields.get_mut(&KEY).unwrap();
    column.storage = StorageClass::Presence;
    column.ty.optional = true;
    room.row_type = plan_type(
        &mut root,
        TypeDef::Row {
            fields: [(KEY, column.ty.clone())].into(),
        },
    );
    root.relations.insert(relation, room);
    let own = plan_type(&mut root, TypeDef::Bool);
    let principal = plan_type(&mut root, TypeDef::Principal);
    let row_type = plan_type(
        &mut root,
        TypeDef::Record {
            fields: [(0, field(own)), (1, field(principal)), (2, field(INT))].into(),
        },
    );
    let view = root.views.get_mut(&VIEW).unwrap();
    let query = root.queries.get_mut(&view.query).unwrap();
    query.inputs.insert(ViewInput::Relation { relation });
    view.inputs = query.inputs.clone();
    query.nodes.push(QueryNode {
        row_type,
        operator: Operator::Present {
            field: FieldUse {
                relation,
                field: KEY,
            },
        },
    });
    let replacement = baseline(&root);
    first.subscription = replacement.subscription;
    first.plans[0] = replacement.plans[0].clone();
    let mut output = views::Output::default();
    output.rows.push(views::Row {
        id: Id::from_bytes([1; 32]),
        label: Label::default(),
        fields: [(
            KEY.0,
            views::Field {
                wrapped: false,
                reason: None,
                value: Some(commonfabric_core_store::schema::Value::Int(7)),
                labels: vec![Label::default()],
                references: Default::default(),
            },
        )]
        .into(),
    });
    let image = [((VIEW, 0), output)].into();
    let mut core = BrowserCore::default();
    core.first_with_views(
        first,
        vec![],
        vec![],
        views::diff(&Default::default(), &image),
    )
    .unwrap();
    core.tick_composed(2000.).unwrap();
    let after = core.tick_composed(3000.).unwrap();
    assert!(
        after
            .children
            .iter()
            .any(|change| matches!(change, Command::Render(Change::SetRegion { arm: None, .. })))
    );
}

#[test]
fn nested_expiry_across_list_items() {
    nested_expiry(Selection::RegionList);
}

#[test]
fn nested_expiry_of_member_reference() {
    nested_expiry(Selection::Member);
}

#[test]
fn nested_expiry_of_forwarded_column() {
    nested_expiry(Selection::Forwarded);
}

#[test]
fn nested_expiry_of_dynamic_reference() {
    nested_expiry(Selection::Dynamic);
}
