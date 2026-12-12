use super::*;

#[test]
fn private_text_requires_both_the_viewers_partition_and_display_clearance() {
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            integrity: vec![],
        })
        .unwrap();
    for (scope, shared, owner, reader, writable, shown) in [
        (Scope::PerUser, false, 1, "owner", true, true),
        (Scope::PerUser, false, 1, "owner", false, false),
        (Scope::PerUser, false, 1, "other", true, false),
        (Scope::PerUser, false, 2, "owner", true, false),
        (Scope::PerUser, true, 1, "owner", true, false),
        (Scope::PerSpace, false, 1, "owner", true, false),
    ] {
        let (plan, relation, input) = text_control(scope, "cf-textarea", shared);
        let verified = verify_plan(&plan).unwrap();
        let mut data = world(&labels);
        let draft = Value::Text("private draft".into());
        let mut insert = |partition| {
            let key = insert_ordered(
                &mut data,
                relation,
                &identity,
                &labels,
                partition as u64,
                [(KEY, draft.clone())],
            );
            data.partitions.insert(key.clone(), vec![partition]);
            data.field_labels.insert((relation, KEY), private.clone());
            key
        };
        let bound = insert(owner);
        if owner != 1 {
            // An equal value in the visible scan cannot authorize the foreign binding.
            insert(1);
        }
        data.inputs.insert(input, (bound, KEY));
        data.destinations.insert(
            Destination::Field(relation, KEY),
            WritePolicy {
                ceiling: if writable {
                    private.clone()
                } else {
                    labels.public()
                },
                integrity: None,
            },
        );
        let viewer = session(&labels, reader, 1);
        let delivery = SubscriptionManager::default()
            .subscribe(
                0,
                request(&verified, viewer.clone()),
                &Evaluator::new(
                    &verified,
                    &data,
                    &viewer,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &mut labels,
                &mut Default::default(),
                65536,
            )
            .unwrap();
        let [Delta::Insert { record, .. }] = delivery.deltas.as_slice() else {
            panic!("expected one visible row")
        };
        let Value::Record(fields) = &*record.value else {
            unreachable!()
        };
        assert_eq!(
            fields.get(&KEY.0).map(|d| &*d.value),
            shown.then_some(&draft)
        );
        assert_eq!(
            delivery.render.changes.iter().any(
                |change| matches!(change, Change::SetHole { value, .. } if *value.value == draft)
            ),
            shown
        );
    }
}
