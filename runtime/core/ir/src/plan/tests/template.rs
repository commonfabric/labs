//! Checks which holes a template shows and how a reviewed gesture finds its
//! declared contract.

use super::*;

fn constant(value: u32) -> Attribute {
    Attribute::Constant {
        value: ConstantId(value),
    }
}

fn hole(value: u32) -> Attribute {
    Attribute::Hole {
        hole: HoleId(value),
    }
}

fn attributes(pairs: &[(&str, Attribute)]) -> PlanTable<Text, Attribute> {
    pairs
        .iter()
        .map(|(name, attribute)| (Text::from(*name), attribute.clone()))
        .collect()
}

fn reviewed(node: u32) -> EventBinding {
    EventBinding {
        target: EventBindingTarget::Reviewed {
            handler: HANDLER,
            node,
            discloses: PlanKeys::new(),
        },
        argument_row_type: ROW,
        arguments: PlanTable::new(),
        lookups: Vec::new(),
        session_reads: PlanKeys::new(),
        prediction: Prediction::ConfirmedOnly,
    }
}

fn element(
    attributes: PlanTable<Text, Attribute>,
    events: &[(&str, EventBinding)],
    children: Vec<TemplateNode>,
) -> TemplateNode {
    TemplateNode::Element {
        tag: Text::from("div"),
        attributes,
        children,
        events: events
            .iter()
            .map(|(name, event)| (Text::from(*name), event.clone()))
            .collect(),
    }
}

fn template(root: TemplateNode) -> TemplateDef {
    TemplateDef {
        view: VIEW,
        root,
        holes: PlanTable::new(),
    }
}

fn strings(values: &[&str]) -> Vec<Constant> {
    values
        .iter()
        .map(|value| Constant::Value {
            ty: ROW,
            value: Literal::String {
                value: Text::from(*value),
            },
        })
        .collect()
}

#[test]
fn shown_holes_are_the_text_and_property_holes_of_this_template_only() {
    let root = element(
        attributes(&[("title", hole(1)), ("class", constant(0))]),
        &[],
        vec![
            TemplateNode::Hole { hole: HoleId(2) },
            TemplateNode::Text {
                value: Text::from("fixed"),
            },
            TemplateNode::Fragment {
                children: vec![TemplateNode::Component {
                    component: Text::from("cf-card"),
                    properties: attributes(&[(
                        "value",
                        Attribute::Named {
                            hole: HoleId(3),
                            shape: Box::new(ValueShape {
                                name: Text::from("value"),
                                kind: Text::from("string"),
                                fields: Vec::new(),
                            }),
                        },
                    )]),
                    events: PlanTable::new(),
                    children: Vec::new(),
                }],
            },
            TemplateNode::Region {
                selector: HoleId(9),
                arms: PlanMap::new(),
                default: None,
            },
        ],
    );
    let shown: Vec<HoleId> = root.shown_holes().into_iter().collect();
    assert_eq!(shown, vec![HoleId(1), HoleId(2), HoleId(3)]);
    assert!(
        TemplateNode::Text {
            value: Text::from("fixed")
        }
        .shown_holes()
        .is_empty()
    );
}

#[test]
fn a_reviewed_action_reads_its_contract_from_the_control_and_nearest_surface() {
    let constants = strings(&["Send", "chat", "owner  device", "  "]);
    let control = element(
        attributes(&[("data-ui-action", constant(0))]),
        &[("click", reviewed(5))],
        Vec::new(),
    );
    let surface = element(
        attributes(&[
            ("data-ui-pattern", constant(1)),
            ("data-ui-event-integrity", constant(2)),
        ]),
        &[],
        vec![TemplateNode::Fragment {
            children: vec![control],
        }],
    );
    let template = template(surface);

    assert!(template.has_reviewed_event());
    assert!(template.reviewed(5).is_some());
    assert!(template.reviewed(6).is_none());
    let (event, contract) = template.reviewed_action(5, &constants).unwrap();
    assert_eq!(event, &reviewed(5));
    assert_eq!(
        contract,
        UiContract {
            action: "Send".to_owned(),
            trusted_pattern: "chat".to_owned(),
            required_event_integrity: vec!["owner".to_owned(), "device".to_owned()],
        }
    );
    assert!(template.reviewed_action(6, &constants).is_none());
    let sites: Vec<u32> = template.reviewed_sites().keys().copied().collect();
    assert_eq!(sites, vec![5]);
}

#[test]
fn a_reviewed_action_has_no_contract_without_a_surface_or_with_an_unusable_declaration() {
    let constants = strings(&["Send", "chat", "owner", "  "]);
    let lone = template(element(
        attributes(&[("data-ui-action", constant(0))]),
        &[("click", reviewed(5))],
        Vec::new(),
    ));
    assert!(lone.reviewed(5).is_some());
    assert!(lone.reviewed_action(5, &constants).is_none());

    for action in [constant(3), hole(1), constant(9)] {
        let declared = template(element(
            attributes(&[
                ("data-ui-pattern", constant(1)),
                ("data-ui-event-integrity", constant(2)),
                ("data-ui-action", action),
            ]),
            &[("click", reviewed(5))],
            Vec::new(),
        ));
        assert!(declared.reviewed_action(5, &constants).is_none());
    }

    let unreviewed = template(element(
        attributes(&[("data-ui-pattern", constant(1))]),
        &[(
            "click",
            EventBinding {
                target: EventBindingTarget::Handler { handler: HANDLER },
                ..reviewed(5)
            },
        )],
        Vec::new(),
    ));
    assert!(!unreviewed.has_reviewed_event());
    assert!(unreviewed.reviewed_sites().is_empty());
}
