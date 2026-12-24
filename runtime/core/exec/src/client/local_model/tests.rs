use super::*;

use crate::browser_fixture as fixture;

fn user(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Label::default()
    }
}

fn row(id: u8, order: u64) -> ConfirmedRow {
    let mut row = fixture::confirmed(id, 1);
    row.row.occurrence = Some(order.to_be_bytes().to_vec());
    row
}

fn first(viewer: &str) -> First {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let item = TemplateId(1);
    plan.templates
        .insert(item, plan.templates[&TemplateId(0)].clone());
    let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
    root.holes.clear();
    root.root = TemplateNode::List {
        view: fixture::VIEW,
        item,
        key: ElementIdentity::Input { from: NodeId(0) },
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
    };
    let mut first = fixture::baseline(&plan);
    first.policy.viewer_role = Some(Role::Reader);
    first.session.principal = viewer.into();
    first.rows = vec![row(1, 1), row(2, 2)];
    first
}

fn site(core: &BrowserCore, id: u8) -> Site {
    let mount = core
        .subscriptions
        .nodes(1)
        .values()
        .find(|node| {
            node.template == TemplateId(1)
                && node
                    .row
                    .as_ref()
                    .is_some_and(|row| *row.id.as_bytes() == [id; 32])
        })
        .unwrap()
        .instance
        .clone();
    let InstanceRef::Explicit(mount) = mount else {
        unreachable!()
    };
    Site { mount, call: 1 }
}

fn tab(viewer: &str) -> BrowserCore {
    let mut core = BrowserCore::default();
    core.first(first(viewer)).unwrap();
    core.tick(0.).unwrap();
    core.local_models.provider = Some(Provider {
        destination: Destination {
            model: "Local test model",
            retention: "Only in this tab",
            ceiling: user(viewer),
        },
        remaining: 8,
        calls: vec![],
    });
    core
}

fn inputs(core: &mut BrowserCore, draft: &str) -> Inputs {
    let mut label = user(&core.session.as_ref().unwrap().principal);
    label.integrity = supplied_label("baker".into()).integrity;
    Inputs {
        menu: Datum::new(Value::Text("Cake".into()), core.labels.public()),
        draft: Datum::new(
            Value::Text(draft.into()),
            core.labels.intern(label).unwrap(),
        ),
        observations: Some(Observations::default()),
    }
}

fn calls(core: &BrowserCore) -> &[Weak<Job>] {
    &core.local_models.provider.as_ref().unwrap().calls
}

fn submit(core: &mut BrowserCore, site: Site, inputs: &Inputs) -> Weak<Job> {
    let before = calls(core).len();
    let preview = core.preview_model(site, inputs).unwrap();
    assert_eq!(calls(core).len(), before);
    core.confirm_model(site, inputs, &preview, &Label::default());
    assert_eq!(calls(core).len(), before + 1);
    assert!(matches!(core.model_display(site), Some(Display::Pending)));
    calls(core)[before].clone()
}

fn assert_quiet(core: &mut BrowserCore) {
    assert!(core.pending.is_empty());
    assert!(core.session_local.is_empty());
    assert_eq!(core.last_event, 0);
    assert_eq!(core.last_sequence, 1);
    let batch = core.tick_composed(0.).unwrap();
    assert!(batch.changes.is_empty() && batch.templates.is_empty() && batch.children.is_empty());
    let rows = core.snapshots[&1].confirmed.rows(&[]);
    assert_eq!(rows.len(), 2);
    for actual in rows {
        assert_eq!(actual.row.fields, fixture::confirmed(1, 1).row.fields);
    }
}

#[test]
fn identical_prompts_are_independent_across_tabs_and_viewers() {
    let mut tabs = [tab("baker"), tab("baker"), tab("guest")];
    for draft in [["nut free", "vegan", "no dairy"], ["lemon"; 3]] {
        let jobs = std::array::from_fn::<_, 3, _>(|i| {
            let core = &mut tabs[i];
            let key = site(core, 1);
            let input = inputs(core, draft[i]);
            let job = submit(core, key, &input);
            assert_eq!(job.upgrade().unwrap().prompt, format!("Cake\n{}", draft[i]));
            assert_quiet(core);
            job
        });
        for done in (0..3).rev() {
            for (index, core) in tabs.iter_mut().enumerate() {
                let key = site(core, 1);
                core.complete_model(
                    key,
                    &jobs[done],
                    if done == 1 {
                        Err(())
                    } else {
                        Ok(format!("<b>{done}</b>"))
                    },
                );
                match core.model_display(key) {
                    Some(Display::Pending) => assert!(index < done),
                    Some(Display::Failed) => assert!(index == 1 && index >= done),
                    Some(Display::PlainText(text)) => {
                        assert!(index != 1 && index >= done);
                        assert_eq!(text, format!("<b>{index}</b>"));
                    }
                    None => panic!("the tab lost its response"),
                }
                assert_quiet(core);
            }
        }
    }
}

#[test]
fn confirmation_consumes_only_the_current_disclosure_once() {
    let mut core = tab("baker");
    let key = site(&core, 1);
    let draft = inputs(&mut core, "no soy");
    let preview = core.preview_model(key, &draft).unwrap();
    {
        let disclosed = preview.upgrade().unwrap();
        assert_eq!(disclosed.prompt, "Cake\nno soy");
        assert_eq!(disclosed.model, "Local test model");
        assert_eq!(disclosed.retention, "Only in this tab");
        assert_eq!(disclosed.label, user("baker"));
    }

    let other = inputs(&mut core, "no eggs");
    core.confirm_model(key, &other, &preview, &Label::default());
    core.confirm_model(key, &draft, &preview, &Label::default());
    let old = core.preview_model(key, &draft).unwrap();
    let current = core.preview_model(key, &draft).unwrap();
    core.confirm_model(key, &draft, &old, &Label::default());
    assert!(calls(&core).is_empty());
    core.confirm_model(key, &draft, &current, &Label::default());
    core.confirm_model(key, &draft, &current, &Label::default());
    assert_eq!(calls(&core).len(), 1);
    assert_eq!(calls(&core)[0].upgrade().unwrap().prompt, "Cake\nno soy");
    let obsolete = core.preview_model(key, &other).unwrap();
    let invalid = inputs(&mut core, &"x".repeat(MAX_TEXT_BYTES));
    assert!(core.preview_model(key, &invalid).is_none());
    assert!(obsolete.upgrade().is_none());
    let again = core.preview_model(key, &other).unwrap();
    core.confirm_model(key, &other, &again, &user("guest"));
    let next = core.preview_model(key, &other).unwrap();
    assert_eq!(calls(&core).len(), 1);
    assert_eq!(calls(&core)[0].upgrade().unwrap().prompt, "Cake\nno soy");
    core.local_models
        .provider
        .as_mut()
        .unwrap()
        .destination
        .retention = "Different terms";
    core.confirm_model(key, &other, &next, &Label::default());
    assert_eq!(calls(&core).len(), 1);
    assert!(calls(&core)[0].upgrade().is_none());
    assert!(core.model_display(key).is_none());
}

#[test]
fn stop_replacement_and_duplicate_delivery_cannot_revive_an_old_answer() {
    let mut core = tab("baker");
    let key = site(&core, 1);
    let a = inputs(&mut core, "A");
    let b = inputs(&mut core, "B");
    let first = submit(&mut core, key, &a);
    core.stop_model(key);
    assert!(first.upgrade().is_none());
    assert!(core.model_display(key).is_none());
    let second = submit(&mut core, key, &b);
    let third = submit(&mut core, key, &a);
    assert!(second.upgrade().is_none());
    core.complete_model(key, &second, Err(()));
    assert!(matches!(core.model_display(key), Some(Display::Pending)));
    core.complete_model(key, &third, Ok("new".into()));
    core.complete_model(key, &third, Err(()));
    core.complete_model(key, &first, Ok("old".into()));
    assert!(matches!(core.model_display(key), Some(Display::PlainText(s)) if s == "new"));
    let fourth = submit(&mut core, key, &a);
    core.complete_model(key, &fourth, Err(()));
    core.complete_model(key, &fourth, Ok("duplicate".into()));
    assert!(matches!(core.model_display(key), Some(Display::Failed)));
    let retry = submit(&mut core, key, &a);
    assert_eq!(retry.upgrade().unwrap().prompt, "Cake\nA");
    core.complete_model(key, &retry, Ok("retry".into()));
    assert!(matches!(core.model_display(key), Some(Display::PlainText(s)) if s == "retry"));
    assert_quiet(&mut core);
}

fn change(
    core: &mut BrowserCore,
    subscription: u32,
    policy: Option<BrowserPolicy>,
    edits: Vec<RowEdit>,
) {
    let sequence = core.last_sequence + 1;
    core.frame(Frame {
        sequence,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            subscription,
            policy,
            request_id: None,
            window: None,
            space_position: sequence,
            user_position: None,
            edits,
        }],
    })
    .unwrap();
}

#[test]
fn moves_preserve_each_call_and_reinsertion_starts_empty() {
    let mut core = tab("baker");
    let draft = inputs(&mut core, "A");
    let a = site(&core, 1);
    let b = site(&core, 2);
    let c = Site { call: 2, ..a };
    let ja = submit(&mut core, a, &draft);
    let jb = submit(&mut core, b, &draft);
    let jc = submit(&mut core, c, &draft);
    change(&mut core, 1, None, vec![RowEdit::Put(Box::new(row(2, 0)))]);
    let moved = core.tick(0.).unwrap();
    assert!(matches!(
        moved.changes.as_slice(),
        [Change::ListMove { .. }, Change::Replaced]
    ));
    assert!(ja.upgrade().is_some() && jb.upgrade().is_some() && jc.upgrade().is_some());
    core.complete_model(a, &jc, Ok("wrong site".into()));
    assert!(matches!(core.model_display(a), Some(Display::Pending)));
    change(
        &mut core,
        1,
        None,
        vec![RowEdit::Remove {
            relation: fixture::REL,
            id: [1; 32],
        }],
    );
    assert!(ja.upgrade().is_none() && jc.upgrade().is_none() && jb.upgrade().is_some());
    core.complete_model(a, &ja, Ok("late".into()));
    core.complete_model(b, &jb, Ok("still current".into()));
    assert!(core.model_display(a).is_none() && core.model_display(b).is_none());
    core.tick(0.).unwrap();
    change(&mut core, 1, None, vec![RowEdit::Put(Box::new(row(1, 1)))]);
    core.tick(0.).unwrap();
    let next = site(&core, 1);
    assert!(core.model_display(next).is_none());
    let fresh = submit(&mut core, next, &draft);
    core.complete_model(next, &ja, Ok("stale".into()));
    assert!(fresh.upgrade().is_some());
    assert!(matches!(core.model_display(b), Some(Display::PlainText(s)) if s == "still current"));
}

#[test]
fn revocation_and_sibling_watermarks_retire_work_before_the_next_paint() {
    for sibling in [false, true] {
        let mut core = tab("baker");
        let mut first = first("baker");
        if sibling {
            first.sequence = 2;
            first.subscription.id = 2;
            core.first(first.clone()).unwrap();
            core.tick(0.).unwrap();
        }
        let key = site(&core, 1);
        let draft = inputs(&mut core, "vegan");
        let pending = submit(&mut core, key, &draft);
        let preview = core.preview_model(key, &draft).unwrap();
        let answer = site(&core, 2);
        let completed = submit(&mut core, answer, &draft);
        let result = if sibling {
            Err(())
        } else {
            Ok("custom".into())
        };
        core.complete_model(answer, &completed, result);
        assert!(core.model_display(answer).is_some());
        first.policy.position.grants += 1;
        first.policy.viewer_role = None;
        change(&mut core, first.subscription.id, Some(first.policy), vec![]);
        assert!(pending.upgrade().is_none() && preview.upgrade().is_none());
        core.complete_model(key, &pending, Err(()));
        assert!(core.model_display(key).is_none());
        core.tick(0.).unwrap();
        assert!(core.preview_model(key, &draft).is_none());
        assert!(core.model_display(answer).is_none());
        assert!(core.local_models.slots.is_empty());
        assert_eq!(calls(&core).len(), 2);
    }
}

#[test]
fn replacing_the_plan_retires_the_mount_even_for_the_same_row() {
    let mut core = tab("baker");
    let key = site(&core, 1);
    let draft = inputs(&mut core, "oats");
    let pending = submit(&mut core, key, &draft);
    let mut incoming = first("baker");
    let mut plan = decode_executable(&incoming.plans[0].bytes).unwrap();
    plan.constants[0] = Constant::Value {
        ty: fixture::INT,
        value: Literal::Int { value: 6 },
    };
    let hash = executable_hash(&plan).unwrap();
    assert_ne!(hash, incoming.subscription.plan);
    incoming.plans[0] = PlanBytes {
        hash,
        bytes: encode_executable(&plan).unwrap(),
    };
    incoming.subscription.plan = hash;
    incoming.request_id = 2;
    incoming.sequence = 2;
    core.first(incoming).unwrap();
    assert!(pending.upgrade().is_none());
    core.tick(0.).unwrap();
    let next = site(&core, 1);
    core.complete_model(next, &pending, Ok("late".into()));
    assert!(core.model_display(next).is_none());
}

#[test]
fn disconnect_unsubscribe_and_session_end_cancel_and_never_replay() {
    for end in 0..4 {
        let mut core = tab("baker");
        let key = site(&core, 1);
        let draft = inputs(&mut core, "vegan");
        let job = submit(&mut core, key, &draft);
        let preview = core.preview_model(key, &draft).unwrap();
        let mut incoming = first("baker");
        incoming.sequence = 2;
        incoming.request_id = 2;
        match end {
            0 => {
                core.reconnect();
                incoming.session.id = vec![2];
            }
            1 => {
                core.unsubscribe(1);
            }
            2 => {
                core.unsubscribe_session(&[1]).unwrap();
                incoming = first("guest");
            }
            _ => incoming.session.id = vec![2],
        }
        let viewer = incoming.session.principal.clone();
        core.first(incoming).unwrap();
        assert!(job.upgrade().is_none() && preview.upgrade().is_none());
        core.tick(0.).unwrap();
        let next = site(&core, 1);
        assert!(core.model_display(next).is_none());
        let input = inputs(&mut core, "vegan");
        if end == 1 {
            assert_eq!(calls(&core).len(), 1);
        } else {
            assert!(core.local_models.provider.is_none());
            assert!(core.preview_model(next, &input).is_none());
            core.local_models.provider = tab(&viewer).local_models.provider;
        }
        let new = submit(&mut core, next, &input);
        core.complete_model(next, &job, Ok("old session".into()));
        assert!(new.upgrade().is_some());
    }
}

#[test]
fn an_unavailable_model_or_unreadable_disclosure_never_dispatches() {
    let mut core = tab("baker");
    let key = site(&core, 1);
    let mut input = inputs(&mut core, "oats");
    let provider = core.local_models.provider.take();
    assert!(core.preview_model(key, &input).is_none());
    core.local_models.provider = provider;
    input.observations = None;
    assert!(core.preview_model(key, &input).is_none());
    input.observations = Some(Observations::default());
    for label in [
        user("guest"),
        Label {
            confidentiality: vec![vec![Atom::Service("unknown".into())]],
            ..Label::default()
        },
    ] {
        input.menu.label = core.labels.intern(label).unwrap();
        assert!(core.preview_model(key, &input).is_none());
    }
    let oversized = inputs(&mut core, &"x".repeat(MAX_TEXT_BYTES));
    assert!(core.preview_model(key, &oversized).is_none());
    assert!(calls(&core).is_empty());
    assert_quiet(&mut core);
}

#[test]
fn visible_controls_alone_cannot_authorize_any_part_of_a_submission() {
    let mut core = tab("baker");
    let key = site(&core, 1);
    core.local_models
        .provider
        .as_mut()
        .unwrap()
        .destination
        .ceiling = Label::default();
    for n in 0..=MAX_CONTROLS {
        let site = Site {
            call: n as u32,
            ..key
        };
        let mut input = inputs(&mut core, "oats");
        input.draft.label = core.labels.public();
        let obs = input.observations.as_mut().unwrap();
        let mut gesture = Label::default();
        let private = user("baker");
        match n % 8 {
            0 => obs.condition = private,
            1 => obs.selection = private,
            2 => obs.membership = private,
            3 => obs.order = private,
            4 => obs.destination = private,
            5 => obs.retention = private,
            6 => obs.button = private,
            _ => gesture = private,
        }
        let challenge = core.preview_model(site, &input).unwrap();
        core.confirm_model(site, &input, &challenge, &gesture);
        assert!(core.model_display(site).is_none());
    }
    assert!(calls(&core).is_empty());
    let mut public = inputs(&mut core, "oats");
    public.draft.label = core.labels.public();
    submit(&mut core, key, &public);
}

#[test]
fn budget_and_failure_are_local_to_the_tab() {
    let mut a = tab("baker");
    let mut b = tab("baker");
    let ka = site(&a, 1);
    let kb = site(&b, 1);
    let input_a = inputs(&mut a, "oats");
    let input_b = inputs(&mut b, "oats");
    a.local_models.provider.as_mut().unwrap().remaining = 1;
    let job = submit(&mut a, ka, &input_a);
    a.complete_model(ka, &job, Ok("x".repeat(MAX_TEXT_BYTES + 1)));
    assert!(matches!(a.model_display(ka), Some(Display::Failed)));
    let retry = a.preview_model(ka, &input_a).unwrap();
    a.confirm_model(ka, &input_a, &retry, &Label::default());
    assert_eq!(calls(&a).len(), 1);
    assert!(matches!(a.model_display(ka), Some(Display::Failed)));
    assert!(b.model_display(kb).is_none());
    submit(&mut b, kb, &input_b);
    assert_quiet(&mut a);
    assert_quiet(&mut b);
}
