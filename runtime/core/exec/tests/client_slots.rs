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
