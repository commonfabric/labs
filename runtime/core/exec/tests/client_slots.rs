//! Exercises slot composition through the browser session API.
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "client/list.rs"]
mod list;
use commonfabric_core_exec::{
    Value,
    client::*,
    render::{Change, Command, InstanceRef},
};

#[test]
fn list_registrations_name_projection_slots_in_document_order() {
    use commonfabric_core_ir::plan::{TemplateId, TemplateNode, WindowAnchor};

    let (mut plan, _) = list::list();
    let root = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root;
    let mut last = root.clone();
    let TemplateNode::List { window, .. } = &mut last else {
        unreachable!()
    };
    window.anchor = WindowAnchor::End;
    *root = TemplateNode::Fragment {
        children: vec![root.clone(), root.clone(), last],
    };
    let mut first = fixture::baseline(&plan);
    first.rows.clear();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let batch = core.tick_composed(0.).unwrap();
    assert_eq!(batch.templates[0].list_windows, [2, 2, 1]);
    assert!(core.tick_composed(1.).unwrap().templates.is_empty());
}

#[test]
fn member_events_follow_the_provider_through_moves_and_stop_on_removal() {
    let (_, first) = list::list();
    let policy = first.policy.clone();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let batch = core.tick_composed(0.).unwrap();
    let mounts: Vec<_> = batch
        .children
        .iter()
        .filter_map(|cmd| match cmd {
            Command::MountSlot {
                instance,
                plan,
                parent,
                ..
            } => {
                assert_eq!(parent.slot, 0);
                Some((*instance, *plan, parent.instance.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(mounts.len(), 3);
    assert_eq!(mounts[1].2, InstanceRef::Explicit(mounts[0].0));
    assert_ne!(mounts[0].1, mounts[2].1);
    assert!(batch.children.iter().any(|c|matches!(c,Command::Minimum{text:Some(d),..} if *d.value==Value::Text("plain <b>title</b>".into()))));
    let gesture = || Gesture {
        instance: InstanceRef::Explicit(mounts[1].0),
        binding: 0,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    };
    for n in 1..=2 {
        let submitted = core.submit(gesture(), 1.).unwrap();
        assert!(submitted.event.is_none());
        assert!(submitted.children.iter().any(|cmd|matches!(cmd,Command::Render(Change::SetHole{instance,value,..}) if instance==&gesture().instance && *value.value==Value::Int(n))));
        if n == 1 {
            core.frame(list::reorder(policy.clone(), 2)).unwrap();
            let moved = core.tick_composed(2.).unwrap();
            assert!(matches!(
                moved.changes.as_slice(),
                [Change::ListMove { .. }]
            ));
            assert!(moved.children.is_empty());
        }
    }
    core.frame(list::reorder(policy, 3)).unwrap();
    assert!(matches!(
        core.tick_composed(3.).unwrap().changes.as_slice(),
        [Change::ListRemove { .. }]
    ));
    is_outdated(core.submit(gesture(), 4.).unwrap());
}

/// The element of a gesture is gone. The page says so, and sends no event.
#[track_caller]
fn is_outdated(submitted: Submission) {
    assert_eq!(submitted.render.changes, [Change::Outdated]);
    assert!(submitted.event.is_none() && submitted.children.is_empty());
}

#[test]
fn an_unpublished_paint_does_not_consume_child_ids_or_events() {
    let (_, first) = list::list();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let mut attempted = vec![];
    assert!(
        core.tick_with(0., |batch| {
            attempted = batch.children;
            Err::<(), _>(commonfabric_core_exec::Refusal::Limit)
        })
        .is_err()
    );
    assert!(!attempted.is_empty());
    let published = core.tick_composed(0.).unwrap();
    assert_eq!(attempted, published.children);
    let instance = published
        .children
        .iter()
        .filter_map(|cmd| {
            if let Command::MountSlot { instance, .. } = cmd {
                Some(*instance)
            } else {
                None
            }
        })
        .nth(1)
        .unwrap();
    let gesture = Gesture {
        instance: InstanceRef::Explicit(instance),
        binding: 0,
        event_type: "change".into(),
        handles: Default::default(),
        payload: Default::default(),
    };
    is_outdated(core.submit(gesture, 1.).unwrap());
    assert!(core.tick_composed(2.).unwrap().children.is_empty());
}

/// A relation of the page in `endless_child` that no view reads.
const UNREAD: commonfabric_core_ir::plan::RelationId = commonfabric_core_ir::plan::RelationId(1);

/// Returns a page with one child, whose view never stops computing.
fn endless_child() -> First {
    use commonfabric_core_ir::plan::*;
    use fixture::{HANDLER, INT, KEY, REL, instruction};

    let mut child = fixture::fixture();
    child.header.lineage = LineageId([7; 32]);
    // The row behind this input is the one that the grouping function reads.
    let input = InputId(0);
    child.inputs.insert(
        input,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: Some(ConstantId(0)),
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    let relation = child.relations.get_mut(&REL).unwrap();
    relation.fields.get_mut(&KEY).unwrap().default = Some(ConstantId(0));
    child.functions[0].body.instructions.push(instruction(
        None,
        Operation::Loop {
            initial: vec![],
            body: Box::new(Block {
                parameters: vec![],
                result: None,
                instructions: vec![],
                exit: Exit::Branch {
                    target: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: vec![],
                    },
                },
            }),
        },
    ));
    let hash = executable_hash(&child).unwrap();
    let mut parent = fixture::fixture();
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
    parent.handlers.get_mut(&HANDLER).unwrap().bound = false;
    let mut unread = parent.relations[&REL].clone();
    let row_type = parent.types[unread.row_type.0 as usize].clone();
    unread.row_type = TypeId(parent.types.len() as u32);
    parent.types.push(row_type);
    parent.relations.insert(UNREAD, unread);
    let root = parent.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    root.root = TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    };
    let mut first = fixture::baseline(&parent);
    let field = FieldUse {
        relation: REL,
        field: KEY,
    };
    first.policy.children.insert(hash, [(input, field)].into());
    first.plans.push(PlanBytes {
        hash,
        bytes: encode_executable(&child).unwrap(),
    });
    first
}

#[test]
fn a_page_with_too_many_plans_names_that_limit_once() {
    use commonfabric_core_exec::Refusal;
    use commonfabric_core_ir::plan::{LineageId, encode_executable, executable_hash};

    let mut plan = fixture::fixture();
    let mut first = fixture::baseline(&plan);
    for lineage in 2..34 {
        plan.header.lineage = LineageId([lineage; 32]);
        first.plans.push(PlanBytes {
            hash: executable_hash(&plan).unwrap(),
            bytes: encode_executable(&plan).unwrap(),
        });
    }
    let mut core = BrowserCore::default();
    assert_eq!(core.first(first.clone()), Err(Refusal::Limit));
    assert_eq!(core.take_limit(), Some(("plans", 32)));
    assert_eq!(core.take_limit(), None);
    first.plans.pop();
    core.first(first).unwrap();
    assert_eq!(core.take_limit(), None);
}

#[test]
fn a_page_names_the_fuel_limit_that_a_child_reached() {
    use commonfabric_core_exec::Refusal;

    let mut core = BrowserCore::default();
    core.first(endless_child()).unwrap();
    assert_eq!(core.tick_composed(0.).err(), Some(Refusal::Limit));
    assert_eq!(core.take_limit(), Some(("fuel", 1_048_576)));
}

#[test]
fn a_page_with_a_hidden_row_names_no_fuel_limit() {
    use commonfabric_core_exec::Refusal;
    use commonfabric_core_kernel::{Atom, Label};

    let mut first = endless_child();
    let mut hidden = fixture::confirmed(2, 1);
    hidden.relation = UNREAD;
    hidden.row.labels.existence = 1;
    first.rows.push(hidden);
    let mut core = BrowserCore::default();
    core.install_label(
        1,
        Label {
            confidentiality: vec![vec![Atom::User("author".into())]],
            ..Label::default()
        },
    )
    .unwrap();
    core.first(first).unwrap();
    assert_eq!(core.tick_composed(0.).err(), Some(Refusal::Limit));
    assert_eq!(core.take_limit(), None);
}

#[test]
fn absent_optional_member_labels_the_record_and_preserves_following_fields() {
    use commonfabric_core_exec::Datum;
    use commonfabric_core_ir::plan::{TypeDef, TypeId};
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};
    use fixture::{INT, field};

    let mut plan = fixture::fixture();
    let record = TypeId(plan.types.len() as u32);
    let mut optional = field(INT);
    optional.optional = true;
    plan.types.push(TypeDef::Record {
        fields: [(0, optional), (1, field(INT))].into(),
    });
    let mut labels = LabelDictionary::new();
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        ..Default::default()
    };
    let absent = Datum::new(Value::Undefined, labels.intern(private.clone()).unwrap());
    let next = Datum::new(Value::Int(42), labels.public());
    let datum = Datum::new(
        Value::Record([(0, absent), (1, next)].into()),
        labels.public(),
    );
    let packed = views::Field::pack(&plan, &field(record), &datum, &labels).unwrap();
    assert_eq!(packed.labels, [private, Label::default()]);
    let restored = packed.restore(&plan, &field(record), &mut labels).unwrap();
    let Value::Record(fields) = &*restored.value else {
        panic!()
    };
    assert!(!fields.contains_key(&0));
    assert_eq!(*fields[&1].value, Value::Int(42));
}

#[test]
fn local_child_rejects_stateful_plan_with_server_projected_descendant() {
    use commonfabric_core_ir::plan::{
        HoleId, InputId, PlanHash, Scope, SinkClass, SiteId, SubPlanMode, SubPlanTarget,
        SubPlanUse, SubPlanUseId, TemplateId,
    };

    let mut leaf = fixture::fixture();
    let leaf_hash = PlanHash([1; 32]);

    let mut stateful = fixture::fixture();
    stateful.inputs.insert(
        InputId(0),
        commonfabric_core_ir::plan::InputDef {
            ty: fixture::INT,
            kind: commonfabric_core_ir::plan::InputKind::Value,
            scope: Some(Scope::PerSession),
            default: None,
            requires_integrity: None,
            wish: None,
        },
    );
    stateful.sub_plans.insert(
        SubPlanUseId(0),
        SubPlanUse {
            site: SiteId([2; 32]),
            target: SubPlanTarget::Plan { hash: leaf_hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let stateful_hash = PlanHash([2; 32]);

    let plans = [(leaf_hash, leaf.clone()), (stateful_hash, stateful.clone())];
    let lookup = |hash: PlanHash| plans.iter().find(|(h, _)| *h == hash).map(|(_, p)| p);
    assert!(projected::local_child(stateful_hash, &lookup));
    assert!(!projected::local_child(leaf_hash, &lookup));

    // Adding a server-checked destination on the descendant disqualifies the
    // enclosing stateful child from pure local browser composition.
    leaf.templates
        .get_mut(&TemplateId(0))
        .unwrap()
        .holes
        .get_mut(&HoleId(0))
        .unwrap()
        .sink = SinkClass::OutsideLink;
    let plans_with_link = [(leaf_hash, leaf), (stateful_hash, stateful)];
    let lookup_with_link = |hash: PlanHash| {
        plans_with_link
            .iter()
            .find(|(h, _)| *h == hash)
            .map(|(_, p)| p)
    };
    assert!(!projected::local_child(stateful_hash, &lookup_with_link));
}

/// A missing result has the form of the result of a handler that returns nothing.
/// A present one is encoded the same with and without `Some`, also in a list.
#[test]
fn a_result_that_can_be_missing_is_encoded_as_its_value_or_as_none() {
    use commonfabric_core_exec::{Datum, Refusal};
    use commonfabric_core_ir::plan::{TypeDef, TypeId};
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_store::schema::Value as Stored;
    use fixture::INT;

    let mut plan = fixture::fixture();
    let optional = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: INT });
    let list = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: optional });
    let public = LabelDictionary::new().public();
    let of = |value| Datum::new(value, public.clone());
    let one = || of(Value::Int(1));
    let some = || of(Value::Some(one()));
    let encoded = |ty, value| encode_result(&plan, ty, &value);
    assert_eq!(encoded(optional, of(Value::Undefined)), Ok(Stored::Unit));
    assert_eq!(encoded(optional, one()), Ok(Stored::Int(1)));
    assert_eq!(encoded(optional, some()), Ok(Stored::Int(1)));
    assert_eq!(
        encoded(INT, of(Value::Undefined)),
        Err(Refusal::InvalidInput)
    );
    let bare = encoded(list, of(Value::Array(vec![one()]))).unwrap();
    assert_eq!(bare, encoded(list, of(Value::Array(vec![some()]))).unwrap());
}
