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

/// A control that may not show the field gets the same empty text whatever the
/// field holds, with the label of an empty text that nobody wrote.
#[test]
fn a_control_that_may_not_show_its_field_gets_the_same_empty_text() {
    use commonfabric_core_exec::client::views;
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            integrity: vec![],
        })
        .unwrap();
    let viewer = session(&labels, "owner", 1);
    let (plan, relation, input) = text_control(Scope::PerUser, "cf-input", false);
    let verified = verify_plan(&plan).unwrap();
    let mut packed = |text: &str, writable: bool| {
        let mut data = world(&labels);
        let value = Value::Text(text.into());
        let key = insert_ordered(&mut data, relation, &identity, &labels, 1, [(KEY, value)]);
        data.partitions.insert(key.clone(), vec![1]);
        data.field_labels.insert((relation, KEY), private.clone());
        data.inputs.insert(input, (key, KEY));
        let ceiling = if writable {
            private.clone()
        } else {
            labels.public()
        };
        let policy = WritePolicy {
            ceiling,
            integrity: None,
        };
        data.destinations
            .insert(Destination::Field(relation, KEY), policy);
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        let mut counters = Default::default();
        let query = plan.views[&VIEW].query;
        let output = eval.query(query, &[], &mut labels, 65536, &mut counters);
        let clearance = viewer.clearance();
        let window = views::pack_window(&eval, clearance, VIEW, &output.unwrap(), &mut labels);
        window.unwrap().rows[0].fields[&KEY.0].clone()
    };
    let shown = packed("first", true);
    assert_ne!(shown.labels, [Label::default()]);
    let empty = packed("", false);
    assert_eq!(empty.labels, shown.labels);
    for text in ["first", "another text"] {
        assert_eq!(packed(text, false), empty);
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
            // A page draws a picture in Markdown as its `alt` text.
            ["first", "![image](https://example.org/private)"],
        ),
        ("cf-avatar", "name", property("name"), ["Ada", "Ben"]),
        ("cf-chip", "label", property("label"), ["Ada", "Ben"]),
        (
            "cf-badge",
            "color",
            property("color"),
            ["danger", "neutral"],
        ),
        (
            "cf-list-item",
            "description",
            property("description"),
            ["first", "second"],
        ),
        (
            "cf-input",
            "placeholder",
            property("placeholder"),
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
        // A drawing takes each of its attributes on every element.
        ("svg", "fill", Attribute, ["#27476b", "red"]),
        ("svg", "d", Attribute, ["M0 0h1", "M0 0h2"]),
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
                    assert_eq!(
                        delivery.render.changes,
                        [Change::ViewRefused { subscription: 0 }]
                    );
                }
            }
        }
    }
}

/// Local rendering checks each destination separately. A readable text hole
/// keeps its field even if a copy button cannot take it. Releasing a button
/// selected by a private row still fails.
#[test]
fn a_private_row_keeps_its_readable_text_but_cannot_release_a_copy_button() {
    let (mut plan, relation) = display_plan(
        "cf-copy-button",
        "text",
        SinkClass::ComponentProperty {
            property: "text".into(),
        },
    );
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    let mut text = template.holes[&HoleId(0)].clone();
    text.sink = SinkClass::Text;
    template.holes.insert(HoleId(1), text);
    template.root = TemplateNode::Fragment {
        children: vec![
            template.root.clone(),
            TemplateNode::Hole { hole: HoleId(1) },
        ],
    };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[1; 32]);
    let reader = session(&labels, "owner", 1);
    let mut data = world(&labels);
    let line = Value::Text("private".into());
    insert_ordered(
        &mut data,
        relation,
        &identity,
        &labels,
        1,
        [(KEY, line.clone())],
    );
    data.existence.insert(relation, private.clone());
    data.field_labels.insert((relation, KEY), private);
    let inputs = Default::default();
    let authority = Default::default();
    let eval = Evaluator::new(&verified, &data, &reader, &identity, &inputs, &authority);
    let delivery = SubscriptionManager::default()
        .subscribe(
            0,
            request(&verified, reader.clone()),
            &eval,
            &mut labels,
            &mut Default::default(),
            65536,
        )
        .unwrap();
    let filled: Vec<_> = delivery
        .render
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::SetHole { hole, value, .. } => Some((*hole, &*value.value)),
            _ => None,
        })
        .collect();
    assert_eq!(filled, [(HoleId(1), &line)]);
    assert_eq!(
        views::check(
            eval,
            &baseline(&plan).subscription,
            reader.clearance().clone(),
            &Default::default(),
            &mut labels,
        ),
        Err(Refusal::Refused)
    );
}

#[test]
fn release_blanks_private_component_properties_and_refuses_unsafe_fetches_and_styles() {
    use commonfabric_core_exec::cfc::{Cause, SinkKind, diagnose, withheld_properties};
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
            "cf-card",
            "content",
            SinkClass::ComponentProperty {
                property: "content".into(),
            },
            SinkKind::Property,
            "private",
        ),
        (
            "cf-message-input",
            "value",
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            SinkKind::Property,
            "private",
        ),
        (
            "cf-submit-input",
            "value",
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            SinkKind::Property,
            "private",
        ),
        (
            "cf-select",
            "value",
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            SinkKind::Property,
            "private",
        ),
        (
            "cf-copy-button",
            "text",
            SinkClass::ComponentProperty {
                property: "text".into(),
            },
            SinkKind::Property,
            "private",
        ),
        (
            "cf-map",
            "center",
            SinkClass::ComponentProperty {
                property: "center".into(),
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
        let check = || {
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
        };
        let ((result, cause), named) = withheld_properties(|| diagnose(check));
        if kind == SinkKind::Property && !matches!(tag, "cf-message-input" | "cf-submit-input") {
            assert_eq!(result, Ok(()));
            assert_eq!(named, [(verified.hash(), (tag.into(), name.into()))].into());
        } else {
            assert_eq!(result, Err(Refusal::Refused));
            assert!(named.is_empty());
        }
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
    // A space may still hold a plan that loads an image from an address.
    for (tag, name, stored) in [
        ("a", "href", false),
        ("img", "src", true),
        ("video", "poster", true),
        ("cf-avatar", "src", true),
    ] {
        let (plan, _) = display_plan(tag, name, SinkClass::Url);
        let verified = verify_plan(&plan);
        assert_eq!(verified.is_ok(), stored, "{tag} {name}");
        assert_eq!(
            verified.and_then(|plan| plan.admit_new()).unwrap_err(),
            commonfabric_core_verify::PlanRejection::InvalidTemplate,
            "{tag} {name}"
        );
    }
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

#[cfg(not(target_arch = "wasm32"))]
mod outside_links {
    use super::*;
    use commonfabric_core_store::schema::Value as Stored;

    const INPUT: &str = "https://example.org/input";
    const FIXED: &str = "https://example.org/fixed";

    #[derive(Clone, Copy)]
    enum Projection {
        EarlyReturn,
        ConditionalSibling,
        ArraySet,
        Shifted,
        ShiftedConstant,
        Constant,
    }

    fn projection(shape: Projection) -> ExecutablePlan {
        let (mut plan, _) = display_plan("a", "href", SinkClass::OutsideLink);
        let text = plan.templates[&TemplateId(0)].holes[&HoleId(0)].ty;
        let row = plan.views[&VIEW].row_type;
        let rows = plan_type(&mut plan, TypeDef::Array { element: row });
        let mut body = PureBody::new(vec![text]);
        let fixed = body.constant(
            text,
            plan_constant(
                &mut plan,
                text,
                Literal::String {
                    value: FIXED.into(),
                },
            ),
        );
        let literal = body.record(row, &[fixed]);
        let input = body.record(row, &[ValueId(0)]);
        let singleton = |record| Operation::ArrayNew {
            elements: vec![record],
        };
        let result = match shape {
            Projection::EarlyReturn | Projection::ConditionalSibling => {
                let boolean = plan_type(&mut plan, TypeDef::Bool);
                let condition = body.constant(
                    boolean,
                    plan_constant(&mut plan, boolean, Literal::Bool { value: true }),
                );
                let dynamic = body.add(rows, singleton(input));
                let arm = |exit| {
                    Box::new(Arm {
                        arguments: vec![dynamic],
                        body: Block {
                            parameters: vec![rows],
                            result: Some(rows),
                            instructions: vec![],
                            exit,
                        },
                    })
                };
                let yes_exit = if matches!(shape, Projection::EarlyReturn) {
                    Exit::Return {
                        value: Some(ValueId(0)),
                    }
                } else {
                    Exit::Yield {
                        value: Some(ValueId(0)),
                    }
                };
                body.add(
                    rows,
                    Operation::If {
                        condition,
                        yes: arm(yes_exit),
                        no: arm(Exit::Yield {
                            value: Some(ValueId(0)),
                        }),
                    },
                );
                body.add(rows, singleton(literal))
            }
            Projection::ArraySet => {
                let index = body.constant(
                    INT,
                    plan_constant(&mut plan, INT, Literal::Int { value: 0 }),
                );
                let array = body.add(rows, singleton(literal));
                body.add(
                    rows,
                    Operation::ArraySet {
                        array,
                        index,
                        value: input,
                    },
                );
                array
            }
            Projection::Shifted => {
                body.add(rows, singleton(literal));
                body.add(rows, singleton(input))
            }
            Projection::Constant | Projection::ShiftedConstant => {
                body.add(rows, singleton(literal))
            }
        };
        let function = body.finish(&mut plan, rows, result);
        if matches!(shape, Projection::Shifted | Projection::ShiftedConstant) {
            // A void instruction changes instruction positions but allocates no slot.
            let f = &mut plan.functions[function.0 as usize];
            f.locals.push(text);
            f.body.instructions.insert(
                0,
                instruction(
                    None,
                    Operation::LocalSet {
                        local: LocalId(0),
                        value: ValueId(0),
                    },
                ),
            );
        }
        let view = plan.views.get_mut(&VIEW).unwrap();
        view.inputs.clear();
        let query = plan.queries.get_mut(&view.query).unwrap();
        query.inputs.clear();
        query.parameters.push(Parameter {
            id: ParameterId(0),
            ty: text,
            source: ParameterSource::Caller,
        });
        query.nodes[0].operator = Operator::ApplyWithArguments {
            sources: vec![],
            arguments: vec![QueryArgument::Parameter { id: ParameterId(0) }],
            function,
            site: SiteId([8; 32]),
        };
        query.identity = ElementIdentity::Untraced;
        plan
    }

    fn packed(
        plan: &ExecutablePlan,
        data: &World,
        arguments: &[Datum],
        labels: &mut LabelDictionary,
    ) -> views::Output {
        packed_within(None, plan, data, arguments, labels)
    }

    /// The page of the owner, whose session states this limit.
    fn packed_within(
        limit: Option<commonfabric_core_kernel::ReadLimit>,
        plan: &ExecutablePlan,
        data: &World,
        arguments: &[Datum],
        labels: &mut LabelDictionary,
    ) -> views::Output {
        let verified = verify_plan(plan).unwrap();
        let mut policy = BrowserPolicy {
            viewer_role: Some(commonfabric_core_store::schema::Role::Owner),
            partition: 1,
            ..Default::default()
        };
        let session = BrowserSession {
            principal: "did:owner".into(),
            id: vec![],
        };
        let (viewer, _) = policy.session(&session, 0, labels).unwrap();
        policy.access.limit = limit;
        let (limited, _) = policy.session(&session, 0, labels).unwrap();
        let identity = SpaceIdentity::new(&[6; 32]);
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let eval = Evaluator::new(&verified, data, &viewer, &identity, &bindings, &authority);
        let output = eval
            .query(
                plan.views[&VIEW].query,
                arguments,
                labels,
                65536,
                &mut Default::default(),
            )
            .unwrap();
        views::pack_window(&eval, limited.clearance(), VIEW, &output, labels).unwrap()
    }

    fn check_release(plan: &ExecutablePlan, output: views::Output, expected: &str) {
        let mut image = views::Image::from([((VIEW, 0), output)]);
        views::release_links(plan, "did:owner", &mut image, |_| unreachable!(), |_| true);
        assert_eq!(
            image[&(VIEW, 0)].rows[0].fields[&KEY.0].value,
            Some(Stored::Opaque(expected.as_bytes().to_vec()))
        );
    }

    fn check_projection(shape: Projection, expected: &str) {
        let plan = projection(shape);
        let mut labels = LabelDictionary::new();
        let argument = Datum::new(Value::Text(INPUT.into()), labels.public());
        let output = packed(&plan, &world(&labels), &[argument], &mut labels);
        let field = &output.rows[0].fields[&KEY.0];
        let url = if matches!(
            shape,
            Projection::ShiftedConstant | Projection::ConditionalSibling
        ) {
            FIXED
        } else {
            INPUT
        };
        assert_eq!(field.value, Some(Stored::Text(url.as_bytes().to_vec())));
        // A public URL without direct-event provenance can pass only as a plan constant.
        assert_eq!(field.labels, [Label::default()]);
        assert_eq!(output.existence, Label::default());
        assert_eq!(output.rows[0].label, Label::default());
        check_release(&plan, output, expected);
    }

    #[test]
    fn nested_return_cannot_establish_a_constant_url() {
        check_projection(Projection::EarlyReturn, "");
    }

    #[test]
    fn conditional_sibling_preserves_a_public_constant_url() {
        check_projection(Projection::ConditionalSibling, FIXED);
    }

    #[test]
    fn mutated_array_cannot_establish_a_constant_url() {
        check_projection(Projection::ArraySet, "");
    }

    #[test]
    fn void_instruction_cannot_substitute_a_different_array() {
        check_projection(Projection::Shifted, "");
    }

    #[test]
    fn void_instruction_preserves_a_public_constant_url() {
        check_projection(Projection::ShiftedConstant, FIXED);
    }

    #[test]
    fn a_constant_url_opens_from_a_confidential_row() {
        let plan = projection(Projection::Constant);
        let mut labels = LabelDictionary::new();
        let argument = Datum::new(Value::Text(INPUT.into()), labels.public());
        let mut output = packed(&plan, &world(&labels), &[argument], &mut labels);
        check_release(&plan, output.clone(), FIXED);
        output.rows[0]
            .label
            .confidentiality
            .push(vec![Atom::User("did:owner".into())]);
        check_release(&plan, output, FIXED);
    }

    #[test]
    fn a_typed_url_opens_from_a_confidential_scan() {
        let (plan, relation) = display_plan("a", "href", SinkClass::OutsideLink);
        let mut labels = LabelDictionary::new();
        let mut data = world(&labels);
        let key = insert_ordered(
            &mut data,
            relation,
            &SpaceIdentity::new(&[6; 32]),
            &labels,
            1,
            // A person can paste spaces around an address.
            [(KEY, Value::Text(format!(" {INPUT}\n").as_str().into()))],
        );
        let direct = Label {
            integrity: vec![commonfabric_core_kernel::links::direct_event(
                "did:owner".into(),
            )],
            ..Default::default()
        };
        data.rows
            .get_mut(&key)
            .unwrap()
            .fields
            .get_mut(&KEY)
            .unwrap()
            .label = labels.intern(direct.clone()).unwrap();
        check_release(&plan, packed(&plan, &data, &[], &mut labels), INPUT);
        let private = Label {
            confidentiality: vec![vec![Atom::User("did:owner".into())]],
            ..Default::default()
        };
        data.existence
            .insert(relation, labels.intern(private.clone()).unwrap());
        let output = packed(&plan, &data, &[], &mut labels);
        assert_eq!(output.existence, private);
        assert_eq!(output.rows[0].fields[&KEY.0].labels, [direct]);
        check_release(&plan, output, INPUT);
    }

    #[test]
    fn a_private_address_is_withheld_from_a_session_that_may_not_read_it() {
        let (plan, relation) = display_plan("a", "href", SinkClass::OutsideLink);
        let mut labels = LabelDictionary::new();
        let mut data = world(&labels);
        let key = insert_ordered(
            &mut data,
            relation,
            &SpaceIdentity::new(&[6; 32]),
            &labels,
            1,
            [(KEY, Value::Text(INPUT.into()))],
        );
        let private = Label {
            confidentiality: vec![vec![Atom::User("did:owner".into())]],
            integrity: vec![commonfabric_core_kernel::links::direct_event(
                "did:owner".into(),
            )],
        };
        data.rows
            .get_mut(&key)
            .unwrap()
            .fields
            .get_mut(&KEY)
            .unwrap()
            .label = labels.intern(private).unwrap();
        for (limit, expected) in [(None, INPUT), (Some(vec![]), "")] {
            let output = packed_within(limit, &plan, &data, &[], &mut labels);
            check_release(&plan, output, expected);
        }
    }
}

fn nested_commands(
    child: &commonfabric_core_exec::InstalledPlan,
    data: &World,
    confirmed: Option<&World>,
    viewer: &Session,
    identity: &SpaceIdentity,
    labels: &mut LabelDictionary,
) -> Vec<commonfabric_core_exec::render::Command> {
    use commonfabric_core_exec::{
        InstalledPlan,
        render::{ChildKey, ChildSnapshot, Composition, Snapshot},
    };

    struct Nested<'a>(&'a InstalledPlan, &'a World, Option<&'a World>);

    impl Snapshot for Nested<'_> {
        fn child(
            &self,
            _: &ChildKey,
            _: &PlanTable<InputId, Datum>,
            _: &mut commonfabric_core_kernel::LabelDictionary,
        ) -> Result<ChildSnapshot<'_>, Refusal> {
            Ok(ChildSnapshot {
                confirmed: self.2,
                installed: self.0,
                instance: vec![3],
                world: self.1,
                provider: None,
                view: VIEW,
            })
        }

        fn minimum(
            &self,
            _: InterfaceId,
            _: commonfabric_core_ir::identity::Id,
        ) -> Result<(ExportFieldId, Datum), Refusal> {
            Err(Refusal::Missing)
        }
    }

    let hash = child.verified().hash();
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
    parent.handlers.get_mut(&HANDLER).unwrap().bound = false;
    let root = parent.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    root.root = TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    };
    let parent = commonfabric_core_verify::verify_plan_with_imports(&parent, &[child]).unwrap();
    let own = world(labels);
    let batch = Composition::default().refresh(
        &Evaluator::new(
            &parent,
            &own,
            viewer,
            identity,
            &Default::default(),
            &Default::default(),
        ),
        &request(&parent, viewer.clone()),
        &Nested(child, data, confirmed),
        labels,
        &mut Default::default(),
        65536,
    );
    batch.unwrap().commands
}

#[test]
fn a_nested_pattern_shows_private_text_only_in_properties_that_stay_with_the_viewer() {
    use commonfabric_core_exec::{InstalledPlan, render::Command};
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("owner".into())]],
            ..Default::default()
        })
        .unwrap();
    let viewer = session(&labels, "owner", 1);
    let text = Value::Text("Ada".into());
    for (tag, name, secret, shown) in [
        ("cf-avatar", "name", true, true),
        ("cf-copy-button", "text", true, false),
        ("cf-copy-button", "text", false, true),
    ] {
        let (mut plan, relation) = display_plan(
            tag,
            name,
            SinkClass::ComponentProperty {
                property: name.into(),
            },
        );
        plan.header.lineage = LineageId([7; 32]);
        let hash = executable_hash(&plan).unwrap();
        let child = InstalledPlan::install(&encode_executable(&plan).unwrap(), hash).unwrap();
        let mut data = world(&labels);
        insert_ordered(
            &mut data,
            relation,
            &identity,
            &labels,
            1,
            [(KEY, text.clone())],
        );
        if secret {
            data.field_labels.insert((relation, KEY), private.clone());
        }

        let commands = nested_commands(&child, &data, None, &viewer, &identity, &mut labels);
        // The child stays on the page, without the value that it may not send.
        let mounted = |command: &Command| matches!(command, Command::MountSlot { .. });
        assert!(commands.iter().any(mounted), "{tag} {name}");
        assert_eq!(
            commands.iter().any(|command| matches!(
                command,
                Command::Render(Change::SetHole { value, .. }) if *value.value == text
            )),
            shown,
            "{tag} {name}"
        );
    }
}

#[test]
fn an_embedded_view_draws_a_pending_value_beside_its_confirmed_trusted_text() {
    use commonfabric_core_exec::{InstalledPlan, render::Command};

    let identity = SpaceIdentity::new(&[6; 32]);
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 1);
    let (mut plan, relation) = display_plan("span", "title", SinkClass::Text);
    plan.header.lineage = LineageId([7; 32]);
    let policy = PolicyId(7);
    plan.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    let mut hole = template.holes[&HoleId(0)].clone();
    hole.sink = SinkClass::Trusted { policy };
    template.holes.insert(HoleId(1), hole);
    template.root = TemplateNode::Fragment {
        children: vec![
            TemplateNode::Hole { hole: HoleId(0) },
            TemplateNode::Hole { hole: HoleId(1) },
        ],
    };
    let hash = executable_hash(&plan).unwrap();
    let child = InstalledPlan::install(&encode_executable(&plan).unwrap(), hash).unwrap();
    let draw = |text: &str| {
        let mut data = world(&labels);
        data.policies.insert(policy, labels.public());
        insert_ordered(
            &mut data,
            relation,
            &identity,
            &labels,
            1,
            [(KEY, Value::Text(text.into()))],
        );
        data
    };
    let confirmed = draw("Ada");
    let pending = draw("Ben");
    let commands = nested_commands(
        &child,
        &pending,
        Some(&confirmed),
        &viewer,
        &identity,
        &mut labels,
    );
    for (index, expected) in [
        (0, Value::Text("Ben".into())),
        (1, Value::Trusted(policy, "Ada".into())),
    ] {
        assert!(
            commands.iter().any(|command| matches!(command,
                Command::Render(Change::SetHole { hole, value, .. })
                    if *hole == HoleId(index) && *value.value == expected
            )),
            "{commands:?}"
        );
    }
}

// DATA-82. The server sends carets only for the fields that this function names.
#[test]
fn the_fields_of_editors_in_parts_of_a_page_are_followed() {
    let (mut plan, relation, input) = text_control(Scope::PerSpace, "cf-textarea", false);
    let state = plan.relations.get_mut(&relation).unwrap();
    let text = state.fields[&KEY].clone();
    let columns = [KEY, FieldId(20), FieldId(21), FieldId(22)];
    for column in columns {
        let mut field = text.clone();
        field.storage = StorageClass::CollaborativeText;
        state.fields.insert(column, field);
    }
    let followed = |plan: &ExecutablePlan| -> Vec<FieldId> {
        let inputs = (columns.into_iter().enumerate())
            .map(|(i, field)| (InputId(input.0 + i as u32), FieldUse { relation, field }))
            .collect();
        let policy = BrowserPolicy {
            inputs,
            ..Default::default()
        };
        let fields = presence::fields(plan, &policy, VIEW);
        fields.into_iter().map(|field| field.field).collect()
    };
    assert_eq!(followed(&plan), []);

    // The view has one editor. A list item and both arms of a condition have
    // one each. The list shows its own view again.
    let edits = |i| PlanMap::from([(HoleId(0), InputId(input.0 + i))]);
    plan.interface.text_editors.insert(VIEW, edits(0));
    let [root, item, arm, other] = [0, 1, 2, 3].map(TemplateId);
    let part = TemplateDef {
        root: TemplateNode::Fragment { children: vec![] },
        ..plan.templates[&root].clone()
    };
    for (i, template) in [(1, item), (2, arm), (3, other)] {
        plan.templates.insert(template, part.clone());
        plan.interface.region_editors.insert(template, edits(i));
    }
    plan.templates.get_mut(&root).unwrap().root = TemplateNode::Fragment {
        children: vec![
            TemplateNode::List {
                view: VIEW,
                item,
                key: ElementIdentity::Input { from: NodeId(0) },
                window: Window {
                    order: vec![],
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: ConstantId(0) },
                },
            },
            TemplateNode::Region {
                selector: HoleId(0),
                arms: [(1, arm)].into(),
                default: Some(other),
            },
        ],
    };
    assert_eq!(followed(&plan), columns);
}
