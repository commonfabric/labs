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

fn display_plan(tag: &str, name: &str, sink: SinkClass) -> (ExecutablePlan, RelationId) {
    let (mut plan, relation, _) = text_control(Scope::PerSpace, "cf-input", false);
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.get_mut(&HoleId(0)).unwrap().sink = sink;
    let attributes = [(name.into(), Attribute::Hole { hole: HoleId(0) })].into();
    template.root = if tag.contains('-') {
        TemplateNode::Component {
            component: tag.into(),
            properties: attributes,
            events: Default::default(),
            children: vec![],
        }
    } else {
        TemplateNode::Element {
            tag: tag.into(),
            attributes,
            events: Default::default(),
            children: vec![],
        }
    };
    (plan, relation)
}

#[test]
fn private_selection_requires_both_clearances_for_every_local_writer() {
    use SinkClass::*;
    use commonfabric_core_exec::cfc::{Cause, diagnose};
    let property = |name: &str| ComponentProperty {
        property: name.into(),
    };
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            ..Default::default()
        })
        .unwrap();
    for (tag, name, sink, worlds) in [
        (
            "a",
            "href",
            OutsideLink,
            ["https://example.org/one", "https://example.org/two"],
        ),
        (
            "cf-markdown",
            "content",
            property("content"),
            ["first", "second"],
        ),
        ("textarea", "rows", Attribute, ["3", "4"]),
        ("cf-textarea", "rows", property("rows"), ["3", "4"]),
        (
            "button",
            "disabled",
            property("disabled"),
            ["true", "false"],
        ),
        (
            "textarea",
            "value",
            property("value"),
            ["draft", "revision"],
        ),
        ("div", "aria-label", Attribute, ["one", "two"]),
        ("div", "style", Style, ["width: 65%", "width: 10%"]),
        ("div", "style", Attribute, ["width: 65%", "width: 10%"]),
        ("button", "style", Style, ["padding:10px", "padding:8px"]),
        (
            "button",
            "style",
            Attribute,
            ["padding:10px", "padding:8px"],
        ),
    ] {
        let (mut plan, relation) = display_plan(tag, name, sink);
        let ty = plan.templates[&TemplateId(0)].holes[&HoleId(0)].ty;
        plan.types[ty.0 as usize] = match name {
            "style" if tag == "button" => TypeDef::Enum {
                cases: [(0, worlds[0].into()), (1, worlds[1].into())].into(),
            },
            "rows" => TypeDef::Int,
            "disabled" => TypeDef::Bool,
            _ => TypeDef::String,
        };
        let verified = verify_plan(&plan).unwrap();
        for (viewer, display, allowed) in [
            ("owner", "owner", true),
            ("owner", "other", false),
            ("other", "owner", false),
        ] {
            for (index, text) in worlds.into_iter().enumerate() {
                let mut data = world(&labels);
                let shown = match name {
                    "rows" => Value::Int(text.parse().unwrap()),
                    "disabled" => Value::Bool(text.parse().unwrap()),
                    _ => Value::Text(text.into()),
                };
                let value = if matches!(plan.types[ty.0 as usize], TypeDef::Enum { .. }) {
                    Value::Enum(index as u32)
                } else {
                    shown.clone()
                };
                insert_ordered(&mut data, relation, &identity, &labels, 1, [(KEY, value)]);
                data.existence.insert(relation, private.clone());
                data.field_labels.insert((relation, KEY), private.clone());
                let reader = session(&labels, viewer, 1);
                let display = session(&labels, display, 1).clearance().clone();
                let inputs = Default::default();
                let authority = Default::default();
                let evaluator =
                    Evaluator::new(&verified, &data, &reader, &identity, &inputs, &authority);
                let mut sub = request(&verified, reader.clone());
                sub.display = display.clone();
                let delivery = SubscriptionManager::default()
                    .subscribe(
                        0,
                        sub,
                        &evaluator,
                        &mut labels,
                        &mut Default::default(),
                        65536,
                    )
                    .unwrap();
                let (result, cause) = diagnose(|| {
                    views::check(
                        evaluator,
                        &baseline(&plan).subscription,
                        display,
                        &Default::default(),
                        &mut labels,
                    )
                });
                if allowed {
                    assert_eq!((result, cause), (Ok(()), None), "{tag} {name}");
                    assert!(matches!(delivery.deltas.as_slice(), [Delta::Insert { .. }]));
                    // Only a server-released destination activates a link.
                    let shown = if name == "href" {
                        Value::Undefined
                    } else {
                        shown
                    };
                    assert!(delivery.render.changes.iter().any(
                        |c| matches!(c, Change::SetHole { value, .. } if *value.value == shown)
                    ));
                    if name == "style" {
                        assert_eq!(
                            delivery.render.templates[0].definition.holes[&HoleId(0)].sink,
                            Style
                        );
                    }
                } else {
                    assert_eq!(
                        (result, cause),
                        (Err(Refusal::Refused), Some(Cause::Clearance))
                    );
                    assert!(matches!(delivery.deltas.as_slice(), [Delta::Refused]));
                    assert_eq!(delivery.render.changes, [Change::Refused { event: None }]);
                }
            }
        }
    }
}

#[test]
fn release_keeps_fetch_and_unreviewed_targets_strict_and_reports_only_coordinates() {
    use commonfabric_core_exec::cfc::{Cause, SinkKind, diagnose};
    let mut labels = LabelDictionary::new();
    let reader = session(&labels, "owner", 1);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    for (tag, name, sink, kind, text) in [
        (
            "img",
            "src",
            SinkClass::Url,
            SinkKind::Url,
            "https://example.org/private",
        ),
        (
            "video",
            "poster",
            SinkClass::Url,
            SinkKind::Url,
            "javascript:private",
        ),
        (
            "div",
            "style",
            SinkClass::Attribute,
            SinkKind::Style,
            "color: url(private)",
        ),
        (
            "cf-markdown",
            "content",
            SinkClass::ComponentProperty {
                property: "content".into(),
            },
            SinkKind::Property,
            "![image](https://example.org/private)",
        ),
        (
            "cf-card",
            "content",
            SinkClass::ComponentProperty {
                property: "content".into(),
            },
            SinkKind::Property,
            "private",
        ),
    ] {
        let (mut plan, relation) = display_plan(tag, name, sink);
        if tag == "img" {
            let root = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root;
            *root = TemplateNode::Fragment {
                children: vec![
                    root.clone(),
                    display_plan("video", "poster", SinkClass::Url).0.templates[&TemplateId(0)]
                        .root
                        .clone(),
                ],
            };
        }
        if tag == "cf-unknown" {
            // Unregistered components must be rejected before release.
            assert!(verify_plan(&plan).is_err());
            continue;
        }
        let verified = verify_plan(&plan).unwrap();
        let mut data = world(&labels);
        insert_ordered(
            &mut data,
            relation,
            &identity,
            &labels,
            1,
            [(KEY, Value::Text(text.into()))],
        );
        data.field_labels.insert((relation, KEY), private.clone());
        let (result, cause) = diagnose(|| {
            views::check(
                Evaluator::new(
                    &verified,
                    &data,
                    &reader,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &baseline(&plan).subscription,
                reader.clearance().clone(),
                &Default::default(),
                &mut labels,
            )
        });
        assert_eq!(result, Err(Refusal::Refused));
        assert_eq!(
            cause,
            Some(Cause::SinkCheck {
                sink: kind,
                view: VIEW,
                template: TemplateId(0),
                hole: HoleId(0)
            })
        );
        assert!(!format!("{cause:?}").contains(text));
        assert_eq!(diagnose(|| ()).1, None);
    }
    let (anchor, _) = display_plan("a", "href", SinkClass::Url);
    assert_eq!(
        verify_plan(&anchor).unwrap_err(),
        commonfabric_core_verify::PlanRejection::InvalidTemplate
    );
    let (unknown, _) = display_plan(
        "cf-unknown",
        "content",
        SinkClass::ComponentProperty {
            property: "content".into(),
        },
    );
    assert_eq!(
        verify_plan(&unknown).unwrap_err(),
        commonfabric_core_verify::PlanRejection::InvalidTemplate
    );
}
