//! Checks what a gesture reaches when a view got a new baseline after the page
//! painted what the person saw (CLIENT-10).

use super::*;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_store::schema::Value as Stored;

/// Shows a button with the number of each card, or only of the first card. A
/// press sends the number.
pub(super) fn cards(list: bool) -> ExecutablePlan {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    buttons(plan, list)
}

/// Shows one button for all cards with the same number. The browser computes
/// these rows, and so it also makes their identifiers.
fn numbers(list: bool) -> ExecutablePlan {
    let mut plan = fixture();
    let button = plan.templates.get_mut(&TemplateId(0)).unwrap();
    button.holes.get_mut(&HoleId(0)).unwrap().field = KEY;
    buttons(plan, list)
}

fn buttons(mut plan: ExecutablePlan, list: bool) -> ExecutablePlan {
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    let button = events.get_mut(&"click".into()).unwrap();
    button.prediction = Prediction::ConfirmedOnly;
    button.arguments = [(KEY, EventArgument::Column { field: KEY })].into();
    if list {
        let key = plan.queries[&plan.views[&VIEW].query].identity.clone();
        let item = TemplateId(1);
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        let list = TemplateDef {
            view: VIEW,
            holes: Default::default(),
            root: TemplateNode::List {
                view: VIEW,
                item,
                key,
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
            },
        };
        let button = std::mem::replace(root, list);
        plan.templates.insert(item, button);
    }
    verify_plan(&plan).unwrap();
    plan
}

/// Makes the first button of `plan` ask for a review of its number.
fn reviewed(plan: &mut ExecutablePlan) {
    plan.interface.reviewed_writers.insert(HANDLER);
    plan.policies
        .insert(PolicyId(0), review_policy(atom_kind::REVIEWED_HANDLER));
    let text = plan_type(plan, TypeDef::String);
    let label = |value: &str| Literal::String {
        value: value.into(),
    };
    let action = plan_constant(plan, text, label("Confirm"));
    let surface = plan_constant(plan, text, label("Review"));
    let TemplateNode::Element {
        events, attributes, ..
    } = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    for (name, value) in [
        ("data-ui-pattern", surface),
        ("data-ui-event-integrity", surface),
        ("data-ui-action", action),
    ] {
        attributes.insert(name.into(), Attribute::Constant { value });
    }
    events.get_mut(&"click".into()).unwrap().target = EventBindingTarget::Reviewed {
        handler: HANDLER,
        node: 0,
        discloses: [HoleId(0)].into(),
    };
    verify_plan(plan).unwrap();
}

/// The message that a server sends for a subscription. Each card has an ID and
/// a number.
pub(super) fn view(plan: &ExecutablePlan, sequence: u64, cards: &[(u8, i64)]) -> First {
    let mut first = baseline(plan);
    first.sequence = sequence;
    first.policy.bindings = plan.policies.keys().map(|&policy| (policy, 0)).collect();
    first.rows = (1u64..)
        .zip(cards)
        .map(|(place, &(id, number))| {
            let mut card = confirmed(id, 1);
            card.row.occurrence = Some(place.to_be_bytes().to_vec());
            card.row.fields = [(KEY.0, Stored::Int(number))].into();
            card
        })
        .collect();
    first
}

/// A page that shows the first card with the number 7, and its button.
fn page(plan: &ExecutablePlan, cards: &[(u8, i64)]) -> (BrowserCore, u32) {
    let mut core = BrowserCore::default();
    core.first(view(plan, 1, cards)).unwrap();
    let paint = core.tick(0.).unwrap();
    assert!(!paint.changes.contains(&Change::Baseline));
    (core, hole(&paint, 7))
}

/// The first message for `plan` on a new connection.
fn reconnected(plan: &ExecutablePlan, cards: &[(u8, i64)]) -> First {
    let mut first = view(plan, 2, cards);
    first.request_id = 2;
    first.session.id = vec![2];
    first
}

fn press(core: &mut BrowserCore, button: u32, behind: u32) -> Submission {
    core.gesture_with(
        click(button),
        0.,
        GestureMode::Commit { behind, waited: 0 },
        Ok,
    )
    .unwrap()
}

/// The number that a press sends, or nothing if the core says that the page
/// changed.
fn sent(submission: &Submission) -> Option<i64> {
    let Some(event) = &submission.event else {
        assert_eq!(submission.render.changes, [Change::Outdated]);
        return None;
    };
    let Value::Int(number) = *event.arguments[&KEY.0].value else {
        panic!("a card has a number")
    };
    Some(number)
}

#[test]
fn a_press_acts_on_the_card_that_the_page_showed_or_on_none() {
    for (list, before, after, expected) in [
        (true, &[(1, 7), (2, 9)][..], &[(1, 7), (2, 9)][..], Some(7)),
        (true, &[(1, 7), (2, 9)], &[(2, 9), (1, 7)], Some(7)),
        (true, &[(1, 7), (2, 9)], &[(3, 5), (1, 7)], Some(7)),
        // The press sends the number that the person saw.
        (true, &[(1, 7), (2, 9)], &[(1, 8), (2, 9)], Some(7)),
        (true, &[(1, 7), (2, 9)], &[(2, 9)], None),
        (true, &[(1, 7), (2, 9)], &[(2, 7)], None),
        (true, &[(1, 7)], &[], None),
        // Without a list, the button stays and can show another card.
        (false, &[(1, 7)], &[(1, 7)], Some(7)),
        (false, &[(1, 7)], &[(2, 9)], None),
        (false, &[(1, 7)], &[], None),
    ] {
        let plan = cards(list);
        for painted in [false, true] {
            let (mut core, button) = page(&plan, before);
            core.first(view(&plan, 2, after)).unwrap();
            if painted {
                let paint = core.tick(0.).unwrap();
                assert!(paint.changes.contains(&Change::Baseline));
            }
            let submission = press(&mut core, button, painted.into());
            let case = format!("{list} {before:?} {after:?} {painted}");
            assert_eq!(sent(&submission), expected, "{case}");
            if let Some(event) = submission.event {
                assert_eq!(event.owning_row, Some([1; 32]), "{case}");
            }
        }
    }
}

#[test]
fn a_computed_row_stays_the_same_row_on_a_new_connection() {
    let before = [(1, 7), (2, 9)];
    for (list, after, expected) in [
        (true, &before[..], Some(7)),
        (true, &[(3, 9), (4, 7)], Some(7)),
        (true, &[(2, 9)], None),
        (false, &before, Some(7)),
        (false, &[(2, 9)], None),
    ] {
        let plan = numbers(list);
        for painted in [false, true] {
            let (mut core, button) = page(&plan, &before);
            core.reconnect();
            core.first(reconnected(&plan, after)).unwrap();
            let case = format!("{list} {after:?} {painted}");
            if painted {
                let paint = core.tick(0.).unwrap();
                // The items of a list keep their elements.
                if after == before {
                    assert_eq!(paint.changes, [Change::Baseline], "{case}");
                }
            }
            let submission = press(&mut core, button, painted.into());
            assert_eq!(sent(&submission), expected, "{case}");
        }
    }
}

#[test]
fn a_computed_row_gets_another_identifier_for_another_person() {
    let plan = numbers(true);
    let mut core = BrowserCore::default();
    let mut keys = vec![];
    for (session, person) in [(1, "reader"), (2, "other")] {
        let mut first = view(&plan, 1, &[(1, 7)]);
        first.session = BrowserSession {
            id: vec![session],
            principal: person.into(),
        };
        core.first(first).unwrap();
        for change in core.tick(0.).unwrap().changes {
            if let Change::ListInsert { key, .. } = change {
                keys.push(key);
            }
        }
        core.unsubscribe_session(&[session]).unwrap();
    }
    assert!(matches!(keys[..], [one, other] if one != other), "{keys:?}");
}

/// The page counts the new baselines of all its views together.
#[test]
fn new_baselines_of_other_views_do_not_refuse_a_press() {
    let plan = cards(true);
    let other = |sequence| {
        let mut first = view(&plan, sequence, &[(3, 5)]);
        first.subscription.id = 2;
        first.subscription.instance = vec![3];
        first
    };
    for (after, expected) in [(&[(1, 7), (2, 9)][..], Some(7)), (&[(2, 9)], None)] {
        for own in 3..=5 {
            let (mut core, button) = page(&plan, &[(1, 7), (2, 9)]);
            core.first(other(2)).unwrap();
            core.tick(0.).unwrap();
            for sequence in 3..=5 {
                core.first(if sequence == own {
                    view(&plan, sequence, after)
                } else {
                    other(sequence)
                })
                .unwrap();
                let paint = core.tick(0.).unwrap();
                assert!(paint.changes.contains(&Change::Baseline));
            }
            assert_eq!(sent(&press(&mut core, button, 3)), expected, "{own}");
        }
    }
}

/// A card with one truth value. It shows its button only while that is true, and
/// a press sends the value.
pub(super) fn open_card() -> ExecutablePlan {
    let mut plan = cards(false);
    plan.queries.remove(&QUERY);
    plan.functions.truncate(2);
    plan.types[INT.0 as usize] = TypeDef::Bool;
    plan.constants[0] = Constant::Value {
        ty: INT,
        value: Literal::Bool { value: true },
    };
    let [button, closed] = [1, 2].map(TemplateId);
    let card = plan.templates.get_mut(&TemplateId(0)).unwrap();
    let open = card.clone();
    card.root = TemplateNode::Region {
        selector: HoleId(0),
        arms: [(1, button)].into(),
        default: Some(closed),
    };
    let mut empty = open.clone();
    empty.holes.clear();
    empty.root = TemplateNode::Fragment { children: vec![] };
    plan.templates.extend([(button, open), (closed, empty)]);
    verify_plan(&plan).unwrap();
    plan
}

/// The part of a card that a paint opened.
pub(super) fn opened(paint: &commonfabric_core_exec::render::RenderBatch) -> InstanceRef {
    let mut regions = paint.changes.iter().filter_map(|change| match change {
        Change::SetRegion {
            instance,
            region,
            arm: Some(_),
        } => Some(InstanceRef::Region(Box::new(instance.clone()), *region)),
        _ => None,
    });
    regions.next().unwrap()
}

#[test]
fn a_press_in_a_part_of_a_card_that_closed_is_refused() {
    let plan = open_card();
    let card = |sequence, id, open| {
        let mut first = view(&plan, sequence, &[(id, 0)]);
        first.rows[0].row.fields = [(KEY.0, Stored::Bool(open))].into();
        first
    };
    for (id, open, accepted) in [(1, true, true), (1, false, false), (2, true, false)] {
        for painted in [false, true] {
            let mut core = BrowserCore::default();
            core.first(card(1, 1, true)).unwrap();
            let button = opened(&core.tick(0.).unwrap());
            core.first(card(2, id, open)).unwrap();
            if painted {
                core.tick(0.).unwrap();
            }
            let mode = GestureMode::Commit {
                behind: painted.into(),
                waited: 0,
            };
            let press = click_on(button);
            let submission = core.gesture_with(press, 0., mode, Ok).unwrap();
            let case = format!("{id} {open} {painted}");
            assert_eq!(submission.event.is_some(), accepted, "{case}");
            if !accepted {
                assert_eq!(submission.render.changes, [Change::Outdated], "{case}");
            }
        }
    }
}

/// A press makes the first card. The connection ends before the server answers,
/// and the answer changes the identifier of the card.
#[test]
fn a_new_card_stays_the_same_card_when_the_answer_comes_on_a_new_connection() {
    let mut plan = cards(false);
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    let button = events.get_mut(&"click".into()).unwrap();
    button.prediction = Prediction::Predict {
        holes: [HoleId(0)].into(),
    };
    let number = EventArgument::Constant {
        value: ConstantId(0),
    };
    button.arguments = [(KEY, number)].into();
    verify_plan(&plan).unwrap();

    let saved = [(8, 7)];
    // The new baseline can already contain the card.
    for (stored, painted, behind) in [false, true]
        .into_iter()
        .flat_map(|stored| [false, true].map(|painted| (stored, painted)))
        .flat_map(|(stored, painted)| [0, 1].map(|behind| (stored, painted, behind)))
    {
        let case = format!("{stored} {painted} {behind}");
        let mut core = BrowserCore::default();
        core.first(view(&plan, 1, &[])).unwrap();
        let [Change::Mount { instance, .. }] = core.tick(0.).unwrap().changes[..] else {
            panic!("the page shows a button without a card")
        };
        let submission = press(&mut core, instance, 0);
        assert_eq!(hole(&submission.render, 7), instance, "{case}");

        core.reconnect();
        let first = reconnected(&plan, if stored { &saved } else { &[] });
        core.first(first).unwrap();
        if painted {
            let paint = core.tick(0.).unwrap();
            assert_eq!(paint.changes, [Change::Baseline], "{case}");
        }
        let card = view(&plan, 1, &saved).rows.remove(0);
        let put = (!stored).then(|| RowEdit::Put(Box::new(card)));
        let mut answer = delta(3, put.into_iter().collect());
        answer.settlements = vec![Settlement {
            id: submission.event.unwrap().id,
            outcome: Outcome::Committed,
            allocations: vec![Allocation {
                site: SiteId([3; 32]),
                ordinal: 0,
                confirmed: [8; 32],
            }],
        }];
        core.frame(answer).unwrap();
        // The element and its number stay.
        let paint = core.tick(0.).unwrap();
        let expected = if painted {
            &[][..]
        } else {
            &[Change::Baseline]
        };
        assert_eq!(paint.changes, expected, "{case}");

        let event = press(&mut core, instance, behind).event;
        let row = event.map(|event| event.owning_row);
        assert_eq!(row, Some(Some([8; 32])), "{case}");
    }
}

#[test]
fn two_presses_in_a_row_each_send_one_event() {
    let plan = cards(true);
    let (mut core, button) = page(&plan, &[(1, 7), (2, 9)]);
    core.first(view(&plan, 2, &[(1, 7), (2, 9)])).unwrap();
    // The reply to the first press paints the new baseline. The second press
    // was made before this reply arrived.
    for behind in [0, 1] {
        let submission = press(&mut core, button, behind);
        let paints = submission.render.changes.contains(&Change::Baseline);
        assert_eq!(paints, behind == 0);
        assert_eq!(sent(&submission), Some(7));
        let ordinal = u64::from(behind) + 1;
        assert!(
            submission
                .event
                .unwrap()
                .id
                .ends_with(&ordinal.to_le_bytes())
        );
    }
    // The person made the next press on the new baseline.
    assert_eq!(sent(&press(&mut core, button, 0)), Some(7));
    assert_eq!(sent(&press(&mut core, button, 1)), None);
}

/// The host can queue a frame while the first press is still in the worker.
#[test]
fn a_frame_between_two_presses_does_not_lose_the_second() {
    let plan = cards(true);
    let (mut core, button) = page(&plan, &[(1, 7), (2, 9)]);
    core.first(view(&plan, 2, &[(1, 7), (2, 9)])).unwrap();
    assert_eq!(sent(&press(&mut core, button, 0)), Some(7));
    core.tick(0.).unwrap();
    assert_eq!(sent(&press(&mut core, button, 1)), Some(7));
}

#[test]
fn a_press_in_an_embedded_view_acts_on_the_card_that_it_showed_or_on_none() {
    use commonfabric_core_exec::render::Command;

    let mut child = cards(false);
    child.header.lineage = LineageId([7; 32]);
    let hash = executable_hash(&child).unwrap();
    let mut parent = fixture();
    scan_template(&mut parent, REL, ROW);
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
    let TemplateNode::Element { children, .. } =
        &mut parent.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    children.push(TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    });
    // The embedded view shows one card with the given ID and number, or is gone.
    let page = |sequence, card: Option<(u8, i64)>| {
        let mut first = view(&parent, sequence, &[(1, 7)]);
        first.plans.push(PlanBytes {
            hash,
            bytes: encode_executable(&child).unwrap(),
        });
        let mounts = card.map(|(id, number)| {
            let number = views::Field {
                wrapped: false,
                reason: None,
                value: Some(Stored::Int(number)),
                labels: vec![Label::default()],
                references: Default::default(),
            };
            let mut output = views::Output::default();
            output.rows.push(views::Row {
                id: Id::from_bytes([id; 32]),
                label: Label::default(),
                fields: [(KEY.0, number)].into(),
            });
            views::Mount {
                parent: 0,
                template: TemplateId(0),
                row: Id::from_bytes([1; 32]),
                slot: 0,
                instance: Id::from_bytes([4; 32]),
                plan: hash,
                view: VIEW,
                changes: views::diff(&Default::default(), &[((VIEW, 0), output)].into()).into(),
            }
        });
        first.policy.mounts = Some(mounts.into_iter().collect());
        first
    };
    for (after, expected) in [
        (Some((7, 7)), Some(7)),
        (Some((7, 8)), Some(7)),
        (Some((9, 9)), None),
        (None, None),
    ] {
        for painted in [false, true] {
            let mut core = BrowserCore::default();
            core.first(page(1, Some((7, 7)))).unwrap();
            let shown = core.tick_composed(0.).unwrap();
            let button = shown.children.iter().find_map(|command| match command {
                Command::MountSlot { instance, .. } => Some(*instance),
                _ => None,
            });
            core.first(page(2, after)).unwrap();
            if painted {
                core.tick_composed(0.).unwrap();
            }
            let submission = press(&mut core, button.unwrap(), painted.into());
            assert_eq!(sent(&submission), expected, "{after:?} {painted}");
        }
    }
}

#[test]
fn a_press_that_two_new_baselines_overtook_is_refused() {
    let plan = cards(true);
    let (mut core, button) = page(&plan, &[(1, 7)]);
    for sequence in [2, 3] {
        core.first(view(&plan, sequence, &[(1, 7)])).unwrap();
        core.tick(0.).unwrap();
    }
    assert_eq!(sent(&press(&mut core, button, 2)), None);
    assert_eq!(sent(&press(&mut core, button, 1)), Some(7));
}

#[test]
fn a_reviewed_press_needs_a_person_who_saw_the_new_baseline() {
    let mut plan = cards(false);
    reviewed(&mut plan);
    for painted in [false, true] {
        let (mut core, button) = page(&plan, &[(1, 7)]);
        assert_eq!(sent(&press(&mut core, button, 0)), Some(7));
        core.first(view(&plan, 2, &[(1, 7)])).unwrap();
        if painted {
            core.tick(0.).unwrap();
        }
        assert_eq!(sent(&press(&mut core, button, painted.into())), None);
        core.tick(0.).unwrap();
        assert_eq!(sent(&press(&mut core, button, 0)), Some(7));
    }
}

#[test]
fn a_paint_that_cannot_be_published_keeps_the_page() {
    let plan = cards(false);
    let (mut core, button) = page(&plan, &[(1, 7)]);
    let fail = |core: &mut BrowserCore| {
        let failed = core.tick_with(0., |_| Err::<(), _>(Refusal::Limit));
        assert_eq!(failed, Err(Refusal::Limit));
    };
    core.first(view(&plan, 2, &[(2, 9)])).unwrap();
    fail(&mut core);
    assert_eq!(sent(&press(&mut core, button, 0)), None);
    core.tick(0.).unwrap();
    core.first(view(&plan, 3, &[(2, 9)])).unwrap();
    fail(&mut core);
    let submission = press(&mut core, button, 0);
    assert_eq!(sent(&submission), Some(9));
    let card = Id::from_bytes([2; 32]);
    assert_eq!(submission.event.unwrap().owning_row, Some(*card.as_bytes()));
}

/// Copies the pressed card once per pass of the same creation statement.
fn copy_cards(count: i64) -> ExecutablePlan {
    let mut plan = cards(true);
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.get_mut(&TemplateId(1)).unwrap().root
    else {
        unreachable!()
    };
    events.get_mut(&"click".into()).unwrap().prediction = Prediction::Predict {
        holes: Default::default(),
    };

    let boolean = plan_type(&mut plan, TypeDef::Bool);
    plan.constants
        .extend([0, 1, count].map(|value| Constant::Value {
            ty: INT,
            value: Literal::Int { value },
        }));
    let mut outer = PureBody::new(vec![ROW]);
    let start = outer.constant(INT, ConstantId(1));
    let mut body = PureBody::new(vec![ROW, INT]);
    body.add(
        REF,
        Operation::RowCreate {
            relation: REL,
            site: SiteId([3; 32]),
            record: ValueId(0),
        },
    );
    let one = body.constant(INT, ConstantId(2));
    let end = body.constant(INT, ConstantId(3));
    let next = body.add(
        INT,
        Operation::IntArithmetic {
            op: Arithmetic::Add,
            left: ValueId(1),
            right: one,
        },
    );
    let condition = body.add(
        boolean,
        Operation::IntCompare {
            op: Comparison::Less,
            left: next,
            right: end,
        },
    );
    outer.instructions.push(instruction(
        None,
        Operation::Loop {
            initial: vec![ValueId(0), start],
            body: Box::new(Block {
                parameters: body.parameters,
                instructions: body.instructions,
                result: None,
                exit: Exit::BranchIf {
                    condition,
                    yes: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: vec![ValueId(0), next],
                    },
                    no: Branch {
                        depth: 0,
                        kind: BranchKind::Leave,
                        arguments: vec![],
                    },
                },
            }),
        },
    ));
    plan.functions[1].body.instructions = outer.instructions;
    verify_plan(&plan).unwrap();
    plan
}

#[test]
fn only_matching_creations_keep_their_elements() {
    // The page copies B. The server can also have A ahead of B at that site.
    for (count, outcome, copies, keep) in [
        (1, Outcome::Committed, vec![(8, 7)], true),
        (1, Outcome::Committed, vec![(8, 6)], false),
        (1, Outcome::Committed, vec![(8, 6), (9, 7)], false),
        (2, Outcome::Committed, vec![(8, 7), (9, 7)], false),
        (1, Outcome::Refused, vec![], false),
    ] {
        let plan = copy_cards(count);
        let (mut core, button) = page(&plan, &[(1, 7)]);
        let submission = press(&mut core, button, 0);
        let key = submission
            .render
            .changes
            .iter()
            .find_map(|change| match change {
                Change::ListInsert { key, .. } => Some(*key),
                _ => None,
            })
            .expect("copy before the answer");
        // A second press copied the provisional card. Its own answer
        // is still outstanding when the server adds A ahead of B.
        let dependent = if count == 1 && copies.len() == 2 {
            let item = submission
                .render
                .changes
                .iter()
                .find_map(|change| match change {
                    Change::ListInsert { item, .. } => Some(*item),
                    _ => None,
                })
                .unwrap();
            let again = press(&mut core, item, 0);
            assert!(
                again
                    .render
                    .changes
                    .iter()
                    .any(|c| matches!(c, Change::ListInsert { .. }))
            );
            Some(again.event.unwrap().id)
        } else {
            None
        };
        let allocations = copies
            .iter()
            .enumerate()
            .map(|(n, &(id, _))| Allocation {
                site: SiteId([3; 32]),
                ordinal: n as u64,
                confirmed: [id; 32],
            })
            .collect();
        let rows = view(&plan, 2, &copies).rows;
        let mut answer = delta(
            2,
            rows.into_iter()
                .map(|row| RowEdit::Put(Box::new(row)))
                .collect(),
        );
        answer.settlements.push(Settlement {
            id: submission.event.unwrap().id,
            outcome,
            allocations,
        });
        core.frame(answer).unwrap();
        let paint = core.tick(1.).unwrap();
        assert_eq!(
            paint
                .changes
                .iter()
                .any(|c| matches!(c, Change::Rekey { from, .. } if *from == key)),
            keep
        );
        assert_eq!(
            paint
                .changes
                .iter()
                .any(|c| matches!(c, Change::ListRemove { key: old, .. } if *old == key)),
            !keep
        );
        assert_eq!(
            paint
                .changes
                .iter()
                .filter(|c| matches!(c, Change::ListInsert { .. }))
                .count(),
            if keep { 0 } else { copies.len() }
        );
        if let Some(id) = dependent {
            assert!(
                !paint
                    .changes
                    .iter()
                    .any(|c| matches!(c, Change::Refused { .. }))
            );
            assert_eq!(
                paint
                    .changes
                    .iter()
                    .filter(|c| matches!(c, Change::ListRemove { .. }))
                    .count(),
                2
            );
            core.frame(settled(3, id.clone(), Outcome::Refused))
                .unwrap();
            assert!(
                core.tick(2.)
                    .unwrap()
                    .changes
                    .iter()
                    .any(|c| matches!(c, Change::Refused { event: Some(event) } if *event == id))
            );
        }
    }
}
