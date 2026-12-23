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
    assert!(core.submit(gesture(), 4.).is_err());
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
    assert!(core.submit(gesture, 1.).is_err());
    assert!(core.tick_composed(2.).unwrap().children.is_empty());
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
