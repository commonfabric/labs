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

fn table<T: Clone>(pairs: &[(&str, T)]) -> PlanTable<Text, T> {
    pairs
        .iter()
        .map(|(name, value)| (Text::from(*name), value.clone()))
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
    attributes: &[(&str, Attribute)],
    events: &[(&str, EventBinding)],
    children: Vec<TemplateNode>,
) -> TemplateNode {
    TemplateNode::Element {
        tag: Text::from("div"),
        attributes: table(attributes),
        children,
        events: table(events),
    }
}

fn component(
    properties: &[(&str, Attribute)],
    events: &[(&str, EventBinding)],
    children: Vec<TemplateNode>,
) -> TemplateNode {
    TemplateNode::Component {
        component: Text::from("cf-button"),
        properties: table(properties),
        events: table(events),
        children,
    }
}

fn template(root: TemplateNode) -> TemplateDef {
    TemplateDef {
        view: VIEW,
        root,
        holes: PlanTable::new(),
    }
}

/// String constants 0 to 4, then a constant that is not a string.
fn constants() -> Vec<Constant> {
    let mut constants: Vec<Constant> = ["Send", "chat", "owner  device", "  ", "outer"]
        .iter()
        .map(|value| Constant::Value {
            ty: ROW,
            value: Literal::String {
                value: Text::from(*value),
            },
        })
        .collect();
    constants.push(Constant::Value {
        ty: ROW,
        value: Literal::Unit,
    });
    constants
}

const BLANK: u32 = 3;
const NOT_TEXT: u32 = 5;
const MISSING: u32 = 9;

#[test]
fn shown_holes_are_the_text_and_property_holes_of_this_template_only() {
    let root = element(
        &[("title", hole(1)), ("class", constant(0))],
        &[],
        vec![
            TemplateNode::Hole { hole: HoleId(2) },
            TemplateNode::Text {
                value: Text::from("fixed"),
            },
            TemplateNode::Fragment {
                children: vec![component(
                    &[(
                        "value",
                        Attribute::Named {
                            hole: HoleId(3),
                            shape: Box::new(ValueShape {
                                name: Text::from("value"),
                                kind: Text::from("string"),
                                fields: Vec::new(),
                            }),
                        },
                    )],
                    &[],
                    vec![TemplateNode::Hole { hole: HoleId(4) }],
                )],
            },
            TemplateNode::Region {
                selector: HoleId(8),
                arms: PlanMap::new(),
                default: None,
            },
            TemplateNode::MemberView {
                member: HoleId(9),
                interface: InterfaceId(0),
                view: VIEW,
            },
        ],
    );
    let shown: Vec<HoleId> = root.shown_holes().into_iter().collect();
    assert_eq!(shown, vec![HoleId(1), HoleId(2), HoleId(3), HoleId(4)]);
}

#[test]
fn a_reviewed_action_reads_its_contract_from_the_control_and_nearest_surface() {
    let outer_surface = [
        ("data-ui-pattern", constant(4)),
        ("data-ui-event-integrity", constant(2)),
    ];
    let inner_surface = [
        ("data-ui-pattern", constant(1)),
        ("data-ui-event-integrity", constant(2)),
    ];
    let action = [("data-ui-action", constant(0))];
    let template = template(element(
        &outer_surface,
        &[],
        vec![
            component(
                &inner_surface,
                &[],
                vec![TemplateNode::Fragment {
                    children: vec![component(&action, &[("click", reviewed(5))], Vec::new())],
                }],
            ),
            element(&action, &[("click", reviewed(7))], Vec::new()),
        ],
    ));
    let constants = constants();

    assert!(template.has_reviewed_event());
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
    let (_, sibling) = template.reviewed_action(7, &constants).unwrap();
    assert_eq!(sibling.trusted_pattern, "outer");
    assert!(template.reviewed_action(6, &constants).is_none());

    let sites = template.reviewed_sites();
    assert_eq!(sites.keys().copied().collect::<Vec<_>>(), vec![5, 7]);
    assert_eq!(sites[&7].event, &reviewed(7));
}

#[test]
fn a_reviewed_action_has_no_contract_without_a_surface() {
    let lone = template(element(
        &[("data-ui-action", constant(0))],
        &[("click", reviewed(5))],
        Vec::new(),
    ));
    assert!(lone.reviewed(5).is_some());
    assert!(lone.reviewed_action(5, &constants()).is_none());
}

#[test]
fn a_reviewed_action_refuses_a_blank_missing_or_non_constant_declaration() {
    let good = [
        ("data-ui-pattern", constant(1)),
        ("data-ui-event-integrity", constant(2)),
        ("data-ui-action", constant(0)),
    ];
    let declared = |attributes: &[(&str, Attribute)]| {
        template(element(attributes, &[("click", reviewed(5))], Vec::new()))
            .reviewed_action(5, &constants())
            .map(|(_, contract)| contract)
    };
    assert!(declared(&good).is_some());
    for replaced in 0..good.len() {
        for bad in [
            constant(BLANK),
            constant(NOT_TEXT),
            constant(MISSING),
            hole(1),
        ] {
            let mut attributes = good.clone();
            attributes[replaced].1 = bad.clone();
            assert!(
                declared(&attributes).is_none(),
                "{} as {bad:?}",
                good[replaced].0
            );
        }
    }
}

#[test]
fn a_handler_event_is_not_a_reviewed_site() {
    let unreviewed = template(element(
        &[("data-ui-pattern", constant(1))],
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
    assert!(unreviewed.reviewed(5).is_none());
    assert!(unreviewed.reviewed_sites().is_empty());
}
