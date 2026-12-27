use super::*;

/// The number of the reviewed control in the templates of this file.
const PRESSED: u32 = 3;

fn text(value: &str) -> TemplateNode {
    TemplateNode::Text {
        value: value.into(),
    }
}

fn hole(id: u32) -> TemplateNode {
    TemplateNode::Hole { hole: HoleId(id) }
}

/// Attributes whose values are constants, by their position in the plan.
fn attributes(names: &[(&str, u32)]) -> PlanTable<Text, Attribute> {
    let attribute = |&(name, value): &(&str, u32)| {
        let value = ConstantId(value);
        (Text::from(name), Attribute::Constant { value })
    };
    names.iter().map(attribute).collect()
}

fn element(attributes: PlanTable<Text, Attribute>, children: Vec<TemplateNode>) -> TemplateNode {
    TemplateNode::Element {
        tag: "span".into(),
        attributes,
        children,
        events: PlanTable::new(),
    }
}

fn component(name: &str, slot: &[(&str, u32)], children: Vec<TemplateNode>) -> TemplateNode {
    TemplateNode::Component {
        component: name.into(),
        properties: attributes(slot),
        events: PlanTable::new(),
        children,
    }
}

/// The words of a control with these children, as the action `Order` on the
/// surface `Bakery`. A press discloses hole 1 as "rye". The control is an HTML
/// element, or the component `name`.
fn words_of(name: Option<&str>, children: Vec<TemplateNode>) -> Option<String> {
    let event = EventBinding {
        target: EventBindingTarget::Reviewed {
            handler: HANDLER,
            node: PRESSED,
            discloses: PlanKeys::from([HoleId(1)]),
        },
        argument_row_type: ROW,
        arguments: PlanTable::new(),
        lookups: vec![],
        session_reads: PlanKeys::new(),
        prediction: Prediction::ConfirmedOnly,
    };
    let events = PlanTable::from([(Text::from("click"), event)]);
    let action = attributes(&[("data-ui-action", 0)]);
    let control = match name {
        Some(name) => TemplateNode::Component {
            component: name.into(),
            properties: action,
            events,
            children,
        },
        None => TemplateNode::Element {
            tag: "button".into(),
            attributes: action,
            children,
            events,
        },
    };
    let surface = attributes(&[("data-ui-pattern", 1), ("data-ui-event-integrity", 1)]);
    let template = TemplateDef {
        view: VIEW,
        root: element(surface, vec![text("Fresh today"), control]),
        holes: PlanTable::new(),
    };
    let constants = ["Order", "Bakery"].map(|value| Constant::Value {
        ty: ROW,
        value: Literal::String {
            value: value.into(),
        },
    });
    let disclosed = |id: HoleId| (id == HoleId(1)).then(|| "rye".to_owned());
    assert_eq!(template.reviewed_words(9, &constants, &disclosed), None);
    template.reviewed_words(PRESSED, &constants, &disclosed)
}

#[test]
fn the_words_of_a_control_are_all_that_it_shows() {
    let shown = |children| words_of(None, children);
    let some = |words: &str| Some(words.to_owned());
    for words in [" Order bread ", "\u{0085}Order", "\u{0085}"] {
        assert_eq!(shown(vec![text(words)]), some(words));
    }
    assert_eq!(shown(vec![text("\u{feff}")]), some("Order"));
    let nested = vec![
        text("Order "),
        element(attributes(&[]), vec![hole(1), text(" bread")]),
        TemplateNode::Fragment {
            children: vec![text(" for "), component("cf-text", &[], vec![text("Ada")])],
        },
    ];
    assert_eq!(shown(nested), some("Order rye bread for Ada"));
    let button = words_of(Some("cf-button"), vec![text("Order bread")]);
    assert_eq!(button, some("Order bread"));

    // A control without words of its own has the name of its action.
    for silent in [vec![], vec![text("  ")], vec![hole(1)], vec![hole(2)]] {
        assert_eq!(shown(silent), some("Order"));
    }
}

/// A part of a text can say the opposite of the whole.
#[test]
fn a_control_that_shows_something_unstated_has_no_words() {
    let list = TemplateNode::MemberView {
        member: HoleId(1),
        interface: InterfaceId(0),
        view: VIEW,
    };
    let slot = [("slot", 1)];
    for other in [
        hole(2),
        list,
        element(attributes(&slot), vec![text("now")]),
        component("cf-text", &slot, vec![text("now")]),
        component("cf-avatar", &[], vec![]),
    ] {
        let children = vec![text("Order bread"), other];
        assert_eq!(words_of(None, children.clone()), None, "{children:?}");
    }
    let unknown = words_of(Some("cf-menu"), vec![text("Order bread")]);
    assert_eq!(unknown, None);
}

#[test]
fn a_policy_names_the_controls_whose_presses_it_accepts() {
    let contract = |action: &str| UiContract {
        action: action.into(),
        trusted_pattern: "Bakery".into(),
        required_event_integrity: vec![],
    };
    let atom = |kind, writer: Option<i64>, action: Option<&str>| {
        let writer = writer.map(|value| AtomParameter::Int { value });
        let contract = action.map(|action| {
            let text = |value: &str| AtomParameter::Text {
                value: value.into(),
            };
            let values = vec![AtomParameter::certified(text("Bakery"))];
            [
                text(action),
                text("Bakery"),
                AtomParameter::Tuple { values },
            ]
        });
        PolicyAtom {
            kind,
            parameters: writer
                .into_iter()
                .chain(contract.into_iter().flatten())
                .collect(),
            guards: Default::default(),
            evidence: Default::default(),
        }
    };
    let alternatives = [
        atom(atom_kind::UI_ACTION, None, Some("Order")),
        atom(atom_kind::REVIEWED_HANDLER, Some(1), Some("Cancel")),
        atom(atom_kind::HANDLER, Some(2), None),
    ];
    let clauses = |atoms: &[PolicyAtom]| Confidentiality {
        clauses: atoms
            .iter()
            .map(|atom| PolicyClause {
                alternatives: [atom.clone()].into(),
            })
            .collect(),
    };
    let mut policy = PolicyDef {
        integrity: IntegrityExpr::None,
        confidentiality: clauses(&[]),
        authorship: None,
        represented_principal: None,
        authorized_writers: Some(clauses(&alternatives)),
    };
    let mut actions: Vec<_> = policy.actions().map(|c| c.action).collect();
    actions.sort();
    assert_eq!(actions, ["Cancel", "Order"]);
    policy.authorized_writers = None;
    assert_eq!(policy.actions().count(), 0);

    // The declaration of a command has the parts of the contract.
    let required = UiContract {
        required_event_integrity: vec!["Reviewed".into()],
        ..contract("Order")
    };
    let control = CommandControl::new(HANDLER, &required);
    let expected = CommandControl {
        handler: HANDLER,
        action: "Order".into(),
        surface: "Bakery".into(),
        integrity: vec!["Reviewed".into()],
    };
    assert_eq!(control, expected);
}

#[test]
fn a_plan_says_which_control_and_which_policies_a_field_has() {
    let mut plan = generated_plan(0).executable;
    let control = |action| {
        CommandControl::new(
            HANDLER,
            &UiContract {
                action,
                trusted_pattern: "Bakery".into(),
                required_event_integrity: vec![],
            },
        )
    };
    let [order, cancel] = ["Order", "Cancel"].map(|name| control(name.to_owned()));
    let interface = &mut plan.interface;
    let columns = PlanKeys::from([use_field()]);
    interface.commands.insert(order.clone(), columns);
    let other = FieldUse {
        field: FieldId(900),
        ..use_field()
    };
    assert!(interface.commands_in(&order, &use_field()));
    assert!(!interface.commands_in(&order, &other));
    assert!(!interface.commands_in(&cancel, &use_field()));

    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.policies.authorized_writers = Some(PolicyId(4));
    relation.fields.get_mut(&FIELD).unwrap().write_ceiling = Some(PolicyId(5));
    let policies = |column| plan.writer_policies(&column).collect::<Vec<_>>();
    assert_eq!(policies(use_field()), [PolicyId(5), PolicyId(4)]);
    assert_eq!(policies(other), [PolicyId(4)]);
    let foreign = FieldUse {
        relation: RelationId(900),
        field: FIELD,
    };
    assert_eq!(policies(foreign), []);
}
