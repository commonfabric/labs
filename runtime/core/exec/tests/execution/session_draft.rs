//! Exercises session edits against a directory delivery that supplies only session inputs.

use super::*;
use commonfabric_core_exec::{
    InstalledPlan,
    render::{Command, RenderBatch},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_store::schema::outcome::{ReasonClass, ReceivedReason as Reason};
use commonfabric_core_verify::verify_plan_with_imports;

const SESSION_LIST: &str = include_str!("../../../../shell/test/session-list.fixture.tsx");

pub(super) fn mount_draft(
    source: &str,
    prepare: impl FnOnce(&mut ExecutablePlan),
) -> (BrowserCore, u32) {
    let (first, _) = draft(source, prepare);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let mounted = core.tick(1.).unwrap();
    let instance = mounted
        .changes
        .iter()
        .find_map(|c| match c {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
        .unwrap();
    (core, instance)
}

pub(super) fn draft(
    source: &str,
    prepare: impl FnOnce(&mut ExecutablePlan),
) -> (First, Box<commonfabric_core_compiler::CompiledPlan>) {
    let compiled = compile_pattern(source);
    (page(&compiled, prepare), compiled)
}

/// Delivers the list view of a compiled pattern without any stored row.
pub(super) fn page(
    compiled: &commonfabric_core_compiler::CompiledPlan,
    prepare: impl FnOnce(&mut ExecutablePlan),
) -> First {
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    prepare(&mut plan);
    let lock = &compiled.updated_lock;
    let mut first = baseline(&plan);
    first.rows.clear();
    first.policy.partition = 41;
    // Only an identifier of this length names an instance that can have rows.
    first.subscription.instance = vec![7; 32];
    // A declared floor still excludes an omitted slot when it resolves to public.
    for &id in plan.policies.keys() {
        first.policy.bindings.insert(id, 0);
    }
    first.subscription.view = ViewId(lock.views.active["entry#ListView.[UI]"]);
    for (&relation, def) in &plan.relations {
        if def.scope == Scope::PerSession {
            for (name, &field) in &lock.fields[&relation.0].active {
                for prefix in ["input", "state"] {
                    if let Some(&id) = lock
                        .exports
                        .active
                        .get(&format!("{prefix}:entry#ListView.{name}"))
                    {
                        first.policy.inputs.insert(
                            InputId(id),
                            FieldUse {
                                relation,
                                field: FieldId(field),
                            },
                        );
                    }
                }
            }
        }
    }
    first
}

fn submit_draft(source: &str) -> Result<Submission, Refusal> {
    let (mut core, instance) = mount_draft(source, |_| {});
    core.submit_with(typed(instance, "Milk"), 2., Ok)
}

pub(super) fn typed(instance: u32, text: &str) -> Gesture {
    let value = Literal::String { value: text.into() };
    Gesture {
        event_type: "cf-input".into(),
        payload: [("detail".into(), GesturePayload::Literal(value))].into(),
        ..click(instance)
    }
}

fn assert_local_typing(submission: Submission) {
    assert_draft(submission, "Milk");
}

fn assert_draft(submission: Submission, expected: &str) {
    assert!(submission.event.is_none());
    assert!(submission.render.changes.iter().any(
        |c| matches!(c, Change::SetHole { value, .. } if *value.value == Value::Text(expected.into()))
    ));
}

#[test]
fn a_button_can_supply_or_omit_an_optional_event_field() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    type List = { draft: PerSession<Default<string, "">> };
    const edit = handler<{ title?: string }, List>((e, s) => {
        s.draft = e.title ?? "Absent";
    });
    export const ListView = pattern((s: PatternState<List>) => {
        const change = edit(s);
        return { [UI]: <button onClick={() => change(CHOICE)}>{s.draft}</button> };
    });
    "#;
    for (choice, expected) in [
        (r#"{ title: "Milk" }"#, "Milk"),
        ("{ title: undefined }", "Absent"),
        ("{}", "Absent"),
    ] {
        let (mut core, instance) = mount_draft(&source.replace("CHOICE", choice), |_| {});
        assert_draft(core.submit_with(click(instance), 2., Ok).unwrap(), expected);
    }
}

/// CLIENT-48: the handler runs in the browser, either alone or
/// before the server, and refuses the gesture there.
#[test]
fn a_handler_that_throws_in_the_browser_shows_its_message() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    type List = { draft: PerSession<Default<string, "">> };
    const edit = handler<void, List>((_, s) => {
        const full = s.draft === "";
        s.draft = "Milk";
        if (full) throw new Error("The list is full.");
    });
    export const ListView = pattern((s: PatternState<List>) => ({
        [UI]: <button onClick={edit(s)}>{s.draft}</button>,
    }));
    "#;
    for prediction in [
        Prediction::SessionLocal,
        Prediction::Predict { holes: [].into() },
    ] {
        let (mut core, instance) = mount_draft(source, |plan| {
            for template in plan.templates.values_mut() {
                if let TemplateNode::Element { events, .. } = &mut template.root {
                    for binding in events.values_mut() {
                        binding.prediction = prediction.clone();
                    }
                }
            }
        });
        let refused = core.submit_with(click(instance), 2., Ok).unwrap();
        assert!(refused.event.is_none());
        let text = "The list is full.".into();
        assert_eq!(refused.render.changes, [Change::Threw { text }]);
        assert!(core.tick(3.).unwrap().changes.is_empty());
    }
}

/// Returns the image of a plan's only view and the identity of its only row.
fn only_view(
    plan: &ExecutablePlan,
    imports: &[&InstalledPlan],
    world: &World,
    labels: &mut LabelDictionary,
) -> (views::Image, Id) {
    let verified = verify_plan_with_imports(plan, imports).unwrap();
    let viewer = session(labels, "reader", 1);
    // The browser derives its identities from the session of `baseline`.
    let mut key = [0; 32];
    key[0] = 1;
    let identity = SpaceIdentity::new(&key);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(&verified, world, &viewer, &identity, &bindings, &authority);
    let (&view, def) = plan.views.first_key_value().unwrap();
    let output = evaluator
        .query(def.query, &[], labels, 65_536, &mut Default::default())
        .unwrap();
    let image = views::pack(&evaluator, viewer.clearance(), view, &output, labels).unwrap();
    let [row] = output.rows.as_slice() else {
        panic!("expected one row")
    };
    ([((view, 0), image)].into(), row.id)
}

#[test]
fn a_session_edit_hides_a_child_that_the_last_delivery_holds() {
    let source = r#"
        import { handler, pattern, type PatternState, type Default, type PerSession, UI }
            from "@commonfabric/pattern-language";
        type List = { shown: PerSession<Default<boolean, true>> };
        const flip = handler<void, List>((_, s) => { s.shown = !s.shown; });
        const Day = pattern((_: PatternState<{}>) => ({ [UI]: <p>Monday</p> }));
        export const ListView = pattern((s: PatternState<List>) => ({ [UI]: <div>
            <button onClick={flip(s)}>Switch</button>{s.shown ? <Day /> : null}
        </div> }));
    "#;
    let (mut first, compiled) = draft(source, |_| {});
    let root = decode_executable(&compiled.plan_bytes).unwrap();
    let [link] = compiled.links.as_slice() else {
        panic!("expected one child")
    };
    let child = decode_executable(&link.plan_bytes).unwrap();
    let hash = PlanHash(link.plan_hash);
    first.plans.push(PlanBytes {
        hash,
        bytes: link.plan_bytes.clone(),
    });
    let installed = InstalledPlan::install(&link.plan_bytes, hash).unwrap();
    let mut labels = LabelDictionary::new();
    let mut world = World::default();
    for (&input, field) in &first.policy.inputs {
        let label = labels.public();
        let key = RowKey {
            relation: field.relation,
            id: Id::from_bytes([5; 32]),
        };
        let shown = Datum::new(Value::Bool(true), label.clone());
        let column = (field.relation, field.field);
        world.field_labels.insert(column, label.clone());
        world.existence.insert(field.relation, label.clone());
        let row = Row {
            existence: label,
            fields: [(field.field, shown)].into(),
        };
        world.inputs.insert(input, (key.clone(), field.field));
        world.partitions.insert(key.clone(), vec![1]);
        world.rows.insert(key, row);
    }
    let (delivered, row) = only_view(&root, &[&installed], &world, &mut labels);
    let (page, _) = only_view(&child, &[], &World::default(), &mut labels);
    let (&template, _) = root
        .templates
        .iter()
        .find(|(_, t)| matches!(t.root, TemplateNode::Application { .. }))
        .unwrap();
    first.policy.mounts = Some(vec![views::Mount {
        parent: 0,
        template,
        row,
        slot: 0,
        instance: Id::from_bytes([4; 32]),
        plan: hash,
        view: *child.views.keys().next().unwrap(),
        changes: views::diff(&Default::default(), &page).into(),
    }]);
    let mut core = BrowserCore::default();
    let changes = views::diff(&Default::default(), &delivered);
    core.first_with_views(first, vec![], vec![], changes)
        .unwrap();
    let before = core.tick_composed(1.).unwrap();
    let mounts = |commands: &[Command]| {
        let mounted = commands.iter();
        mounted
            .filter(|c| matches!(c, Command::MountSlot { plan, .. } if *plan == hash))
            .count()
    };
    assert_eq!(mounts(&before.children), 1);
    let instance = before
        .roots
        .changes
        .iter()
        .find_map(|c| match c {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
        .unwrap();
    // The region's new arm removes the child from the page.
    let arms = |batch: &RenderBatch| -> Vec<Option<u32>> {
        let changes = batch.changes.iter();
        changes
            .filter_map(|c| match c {
                Change::SetRegion { arm, .. } => Some(*arm),
                _ => None,
            })
            .collect()
    };
    let hidden = core.submit_with(click(instance), 2., Ok).unwrap();
    assert_eq!(arms(&hidden.render), [Some(0)]);
    assert_eq!(mounts(&hidden.children), 0);
    let shown = core.submit_with(click(instance), 3., Ok).unwrap();
    assert_eq!(arms(&shown.render), [Some(1)]);
    assert_eq!(mounts(&shown.children), 1);
}

#[test]
fn a_loop_in_a_local_handler_ends_or_uses_up_the_fuel() {
    let source = r#"
    import { type Default, handler, pattern, type PatternState, type PerSession, UI }
        from "@commonfabric/pattern-language";
    type List = { draft: PerSession<Default<string, "">> };
    const edit = handler<{ step: number }, List>(({ step }, s) => {
        let text = "";
        for (let i = 0; i < 4; i += step) {
            if (text === "xx") break;
            text += "x";
        }
        while (step === 0) {}
        s.draft = text;
    });
    export const ListView = pattern((s: PatternState<List>) => {
        const change = edit(s);
        return { [UI]: <button onClick={() => change({ step: STEP })}>{s.draft}</button> };
    });
    "#;
    for (step, draft) in [
        ("1", Some("xx")),
        ("3", Some("xx")),
        ("5", Some("x")),
        ("0", None),
    ] {
        let (mut core, instance) = mount_draft(&source.replace("STEP", step), |_| {});
        let submission = core.submit_with(click(instance), 2., Ok);
        match draft {
            Some(draft) => assert_draft(submission.unwrap(), draft),
            None => assert_limit(submission.unwrap(), "fuel", 1_048_576),
        }
    }
}

/// A handler at its limit ends just the gesture. The page remains usable.
fn assert_limit(submission: Submission, name: &str, value: u64) {
    assert!(submission.event.is_none());
    let message = format!("The handler reached the {name} limit ({value}).");
    let text = message.as_str().into();
    assert_eq!(submission.render.changes, [Change::Threw { text }]);
}

/// Runs the handler before sending the event to the server.
fn predict(plan: &mut ExecutablePlan) {
    for template in plan.templates.values_mut() {
        if let TemplateNode::Element { events, .. } = &mut template.root {
            for binding in events.values_mut() {
                binding.prediction = Prediction::Predict { holes: [].into() };
            }
        }
    }
}

/// CORE-111. Each occurrence in an event pays for its first store.
#[test]
fn an_event_that_carries_one_text_several_times_pays_for_every_copy() {
    let source = r#"
    import { type Default, handler, pattern, type PatternState, type PerSession, UI }
        from "@commonfabric/pattern-language";
    type List = {
        draft: PerSession<Default<string, "TEXT">>;
        kept: PerSession<Default<string[], []>>;
    };
    const keep = handler<{ texts: string[] }, List>(({ texts }, s) => { s.kept = texts; });
    export const ListView = pattern((s: PatternState<List>) => {
        const save = keep(s);
        return { [UI]: <button onClick={() => save({ texts: [COPIES] })}>Save</button> };
    });
    "#;
    let length = 50_000;
    let source = source.replace("TEXT", &"x".repeat(length));
    // The bytes of 24 copies exceed the fuel of a handler, and those of 680
    // copies exceed what any event can carry.
    for (copies, accepted) in [(1, true), (24, true), (680, false)] {
        let source = source.replace("COPIES", &vec!["s.draft"; copies].join(", "));
        let (mut core, instance) = mount_draft(&source, predict);
        let submission = core.submit_with(click(instance), 2., Ok);
        if !accepted {
            assert_limit(submission.unwrap(), "value-bytes", 32 * 1024 * 1024);
            continue;
        }
        let event = submission.unwrap().event.unwrap();
        let [texts] = event.arguments.values().collect::<Vec<_>>()[..] else {
            panic!("expected one argument")
        };
        assert_eq!(texts.children().count(), copies);
    }
}

/// A second write of the same event field costs the handler its own fuel.
#[test]
fn predicted_writes_share_the_servers_base_fuel_limit() {
    let source = r#"
    import { type Default, handler, pattern, type PatternState, type PerSession, UI }
        from "@commonfabric/pattern-language";
    type List = {
        draft: PerSession<Default<string, "TEXT">>;
        first: PerSession<Default<string[], []>>;
        second: PerSession<Default<string[], []>>;
    };
    const keep = handler<{ text: string[] }, List>(({ text }, s) => {
        s.first = text;
        s.second = text;
    });
    export const ListView = pattern((s: PatternState<List>) => {
        const save = keep(s);
        return { [UI]: <button onClick={() => save({ text: [COPIES] })}>Save</button> };
    });
    "#;
    for (length, fits) in [(49_000, true), (51_000, false)] {
        let source = source
            .replace("TEXT", &"x".repeat(length))
            .replace("COPIES", &["s.draft"; 20].join(", "));
        let (mut core, instance) = mount_draft(&source, predict);
        let submission = core.submit_with(click(instance), 2., Ok);
        if fits {
            assert!(submission.unwrap().event.is_some());
        } else {
            assert_limit(submission.unwrap(), "fuel", 1_000_000);
        }
    }
}

#[test]
fn switching_a_null_branch_replaces_the_buttons_and_their_bindings() {
    let source = r#"
        import { handler, pattern, type PatternState, type Default, type PerSession, UI }
            from "@commonfabric/pattern-language";
        type List = {
            first: PerSession<Default<boolean, false>>;
            draft: PerSession<Default<string, "">>;
        };
        const flip = handler<void, List>((_, s) => { s.first = !s.first; });
        const choose = handler<{ title: string }, List>((e, s) => { s.draft = e.title; });
        export const ListView = pattern((s: PatternState<List>) => {
            const pick = choose(s);
            return { [UI]: <div>
                <button onClick={flip(s)}>Switch</button>
                {["Red", "Blue"].map(title => s.first
                    ? <button onClick={() => pick({title})}>{title}</button> : null)}
                {["Green", "Gold"].map(title => s.first
                    ? null : <button onClick={() => pick({title})}>{title}</button>)}
                <p>{s.draft}</p>
            </div> };
        });
    "#;
    let (mut core, instance) = mount_draft(source, |_| {});
    let mut previous = Vec::new();
    for (time, titles) in [(2., ["Red", "Blue"]), (3., ["Green", "Gold"])] {
        let switched = core.submit_with(click(instance), time, Ok).unwrap();
        assert!(switched.event.is_none());
        for hidden in previous.drain(..) {
            assert!(matches!(
                core.submit_with(click_on(hidden), time, Ok),
                Err(Refusal::Missing)
            ));
        }
        let buttons: Vec<_> = switched
            .render
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::SetHole {
                    instance, value, ..
                } if matches!(*value.value, Value::Text(_)) => {
                    Some((instance.clone(), value.value.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(buttons.len(), titles.len());
        for ((button, shown), title) in buttons.into_iter().zip(titles) {
            assert_eq!(*shown, Value::Text(title.into()));
            previous.push(button.clone());
            assert_draft(core.submit_with(click_on(button), time, Ok).unwrap(), title);
        }
    }
}

#[test]
fn a_bound_verb_receives_a_present_optional_argument() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, UI,
    } from "@commonfabric/pattern-language";
    type List = { name: Default<string, ""> };
    const choose = handler<{ title?: string }, List>((e) => e.title ?? "Absent");
    export const ListView = pattern((s: PatternState<List>) => {
        const change = choose(s);
        return { change, [UI]: <button onClick={() => change({ title: "Milk" })}>Choose</button> };
    });
    "#;
    let (mut core, instance) = mount_draft(source, |plan| {
        // Route the compiled click through a verb with the same signature.
        let binding = plan
            .templates
            .values_mut()
            .find_map(|template| {
                let TemplateNode::Element { events, .. } = &mut template.root else {
                    return None;
                };
                events.get_mut(&"click".into())
            })
            .unwrap();
        let EventBindingTarget::Handler { handler } = binding.target else {
            panic!("expected a button bound to the handler")
        };
        binding.target = EventBindingTarget::VerbRef {
            reference: Binding::Verb {
                handler,
                state: Default::default(),
            },
        };
        binding.prediction = Prediction::ConfirmedOnly;
        let signature = plan.functions[plan.handlers[&handler].function.0 as usize].signature;
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Verb { signature },
        });
        verify_plan(plan).unwrap();
    });
    let event = core.submit(click(instance), 2.).unwrap().event.unwrap();
    assert!(matches!(event.target, Some(Target::Handler(_, _))));
    assert_eq!(
        *event.arguments.values().next().unwrap().value,
        Value::Text("Milk".into())
    );
}

/// This page lacks the text that the button replaces, so only the server can
/// run the handler, and it needs the draft for that (CLIENT-53). The person who
/// typed the draft is its author, which does not make it private.
#[test]
fn a_save_that_only_the_server_can_run_carries_the_typed_draft() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    type Draft = { draft: PerSession<string | undefined> };
    type List = Draft & { saved: Default<string, ""> };
    const edit = handler<{ detail: { value: string } }, Draft>(({ detail }, s) => {
        s.draft = detail.value;
    });
    const save = handler<void, List>((_, s) => {
        s.saved = s.draft ?? "No draft";
        s.draft = undefined;
    });
    export const ListView = pattern((s: PatternState<List>) => ({
        [UI]: <div>
            <cf-input value={s.draft ?? ""} oncf-input={edit(s)} />
            <button onClick={save(s)}>Save</button>
        </div>
    }));
    "#;
    let (mut core, instance) = mount_draft(source, |_| {});
    let sent = |core: &mut BrowserCore, time| {
        let gesture = Gesture {
            binding: 1,
            ..click(instance)
        };
        let event = core.submit(gesture, time).unwrap().event.unwrap();
        let sent = event.session_values.fields.into_values().map(|v| v.value);
        sent.collect::<Vec<_>>()
    };
    assert_eq!(sent(&mut core, 2.), [Value::Undefined.into()]);
    core.submit(typed(instance, "Milk"), 3.).unwrap();
    assert_eq!(sent(&mut core, 4.), [Value::Text("Milk".into()).into()]);
}

/// The page lacks the text that `save` and `keep` add to, so both go to the
/// server, which holds no row of a list of the tab. The event states each row in
/// the order of the list, with the fields that its handler reads (CLIENT-53).
#[test]
fn an_event_states_the_rows_of_the_list_that_its_handler_reads() {
    use commonfabric_core_exec::{
        Reference,
        client::tab_lists::{TabLists, has_row, valid_lists},
    };

    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    interface Line { text: string; done: Default<boolean, false> }
    type Tab = { lines: PerSession<Default<Line[], []>>; chosen?: PerSession<Line> };
    type List = Tab & { saved: Default<string, ""> };
    const write = handler<void, Tab>((_, s) => {
        s.lines.push({ text: "abc".slice(s.lines.length, s.lines.length + 1) });
    });
    const choose = handler<void, Tab>((_, s) => { s.chosen = s.lines.at(1); });
    const save = handler<void, List>((_, s) => { s.saved += s.lines.at(-1)?.text ?? ""; });
    const keep = handler<void, List>((_, s) => { s.saved += s.chosen?.text ?? ""; });
    export const ListView = pattern((s: PatternState<List>) => ({ [UI]: <div>
        <button onClick={write(s)}>Write</button><button onClick={choose(s)}>Choose</button>
        <button onClick={save(s)}>Save</button><button onClick={keep(s)}>Keep</button>
    </div> }));
    "#;
    let (first, compiled) = draft(source, |_| {});
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let policy = first.policy.clone();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let mounted = core.tick(1.).unwrap();
    let mut instances = mounted.changes.iter().filter_map(|change| match change {
        Change::Mount { instance, .. } => Some(*instance),
        _ => None,
    });
    let instance = instances.next().unwrap();
    let mut time = 1.;
    let mut press = |binding| {
        time += 1.;
        let gesture = Gesture {
            binding,
            ..click(instance)
        };
        core.submit(gesture, time).unwrap().event
    };
    let texts = |lists: &TabLists| {
        let rows = lists.values().flatten();
        let values = rows.map(|row| {
            // The handler does not read whether the line is done.
            assert_eq!(row.fields.len(), 1);
            row.fields.values().next().unwrap().value.clone()
        });
        values.collect::<Vec<_>>()
    };
    let written = |texts: &[&str]| -> Vec<_> {
        let values = texts.iter().map(|text| Value::Text((*text).into()).into());
        values.collect()
    };

    // A list without rows is stated too, so that the server knows it is empty.
    let event = press(2).unwrap();
    assert_eq!(event.session_values.lists.len(), 1);
    assert_eq!(texts(&event.session_values.lists), []);

    for _ in 0..3 {
        assert!(press(0).is_none());
    }
    let event = press(2).unwrap();
    let lists = event.session_values.lists;
    assert_eq!(texts(&lists), written(&["a", "b", "c"]));
    assert!(event.causes.is_empty());

    // The tab's own field names a row, whose list goes with the event.
    assert!(press(1).is_none());
    let event = press(3).unwrap();
    assert_eq!(
        texts(&event.session_values.lists),
        written(&["a", "b", "c"])
    );
    let own = event.session_values.fields.into_values();
    let named: Vec<_> = own
        .filter_map(|value| match &*value.value {
            Value::Reference(Reference::Row(row)) => Some(row.id),
            _ => None,
        })
        .collect();
    let (&relation, rows) = lists.first_key_value().unwrap();
    assert_eq!(named, [rows[1].id]);
    assert!(has_row(&lists, rows[1].id.as_bytes()));
    assert!(!has_row(&lists, &[7; 32]));

    // The server takes the lists that a page can have, and no others.
    let handler = &plan.handlers[&event.handler];
    assert!(valid_lists(&plan, handler, &policy, &lists));
    let changed = |change: &dyn Fn(&mut TabLists)| {
        let mut lists = lists.clone();
        change(&mut lists);
        valid_lists(&plan, handler, &policy, &lists)
    };
    let labels = LabelDictionary::new();
    let truth = Datum::new(Value::Bool(true), labels.public());
    let read = *rows[0].fields.keys().next().unwrap();
    let mut others = plan.relations[&relation].fields.keys();
    let unread = *others.find(|field| **field != read).unwrap();
    let stored = plan.relations.iter();
    let mut stored = stored.filter(|(_, def)| def.scope != Scope::PerSession);
    let stored = *stored.next().unwrap().0;
    let list = |lists: &mut TabLists| lists.remove(&relation).unwrap();
    for (what, taken) in [
        (
            "fewer rows",
            changed(&|lists| drop(lists.get_mut(&relation).unwrap().pop())),
        ),
        (
            "a row twice",
            !changed(&|lists| {
                let rows = lists.get_mut(&relation).unwrap();
                rows.push(rows[0].clone());
            }),
        ),
        (
            "a value of another type",
            !changed(&|lists| {
                let rows = lists.get_mut(&relation).unwrap();
                rows[0].fields.insert(read, truth.clone());
            }),
        ),
        (
            "a field that the handler does not read",
            !changed(&|lists| {
                let rows = lists.get_mut(&relation).unwrap();
                rows[0].fields.insert(unread, truth.clone());
            }),
        ),
        (
            "rows of the space",
            !changed(&|lists| {
                let rows = list(lists);
                lists.insert(stored, rows);
            }),
        ),
    ] {
        assert!(taken, "{what}");
    }
}

/// A server's run counts only if the event stated every list and field of the
/// tab that it read, and if it stores no reference to a row of the tab.
#[test]
fn a_run_with_stated_rows_reads_only_what_the_event_stated() {
    use commonfabric_core_exec::{
        Reference,
        client::tab_lists::{TabRow, TabValues, knew_reads, leaves_row, may_name},
        runtime::{Change, Destination, Observations, Run, Staged},
    };

    let source = r#"
    import { handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
    interface Line { text: string }
    type List = { lines: PerSession<Line[]>; kept: Line[] };
    const save = handler<void, List>((_, s) => {
        for (const line of s.lines) s.kept.push({ text: line.text });
    });
    export const ListView = pattern((s: PatternState<List>) => ({ [UI]: <div>
        {s.lines.map((line) => <p>{line.text}</p>)}{s.kept.map((line) => <p>{line.text}</p>)}
        <button onClick={save(s)}>Save</button>
    </div> }));
    "#;
    let (first, compiled) = draft(source, |_| {});
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let list = |of_tab: bool| {
        let lines = plan.relations.iter().filter(|(id, def)| {
            (def.scope == Scope::PerSession) == of_tab
                && !def.presence()
                && !(first.policy.inputs.values()).any(|own| own.relation == **id)
                && def.fields.len() == 1
        });
        let mut lines = lines.map(|(id, def)| (*id, *def.fields.keys().next().unwrap()));
        lines.next().unwrap()
    };
    let ((relation, field), (kept, kept_field)) = (list(true), list(false));

    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let datum = |value| Datum::new(value, public.clone());
    let row = |relation, id| RowKey {
        relation,
        id: Id::from_bytes([id; 32]),
    };
    let reference = |key: RowKey| datum(Value::Reference(Reference::Row(key)));
    let text = datum(Value::Text("Milk".into()));
    let stated = |value: &Datum| TabValues {
        lists: [(
            relation,
            vec![TabRow {
                id: row(relation, 1).id,
                fields: [(field, value.clone())].into(),
            }],
        )]
        .into(),
        ..Default::default()
    };
    let run = |observations, change: Option<Change>| Run {
        branch_label: public.clone(),
        result: Ok(datum(Value::Undefined)),
        changes: Vec::from_iter(change.map(|change| Staged {
            bound_verbs: Default::default(),
            text: None,
            change,
            destination: Destination::Field(kept, kept_field),
            site: InstructionSite {
                function: FunctionId(0),
                block_path: vec![],
                instruction: 0,
            },
            label: public.clone(),
        })),
        observations,
        fuel_used: 0,
        fuel_label: public.clone(),
        bound: None,
    };

    let values = stated(&text);
    let reads = |fields: &[RowKey], scans: &[RelationId]| Observations {
        fields: (fields.iter())
            .map(|key| {
                let read = if key.relation == kept {
                    kept_field
                } else {
                    field
                };
                ((key.clone(), read), text.clone())
            })
            .collect(),
        scans: scans.iter().copied().collect(),
        ..Default::default()
    };
    for (what, observed, known) in [
        (
            "the stated list",
            reads(&[row(relation, 1)], &[relation]),
            true,
        ),
        (
            "a row that is not stated",
            reads(&[row(relation, 2)], &[]),
            false,
        ),
        ("rows of the space", reads(&[row(kept, 2)], &[kept]), true),
    ] {
        let run = run(observed, None);
        assert_eq!(knew_reads(&plan, &run, &values, false), known, "{what}");
        let without = knew_reads(&plan, &run, &TabValues::default(), false);
        assert_eq!(without, what == "rows of the space", "{what}");
    }

    let stored = |value| Change::Set(row(kept, 3), kept_field, value);
    for (what, change, leaves) in [
        ("a text", stored(text.clone()), false),
        ("a row of the space", stored(reference(row(kept, 2))), false),
        (
            "a row of the tab",
            stored(reference(row(relation, 1))),
            true,
        ),
        (
            "a row of the tab, in the tab",
            Change::Set(row(relation, 2), field, reference(row(relation, 1))),
            false,
        ),
    ] {
        let run = run(Observations::default(), Some(change));
        assert_eq!(leaves_row(&plan, &run), leaves, "{what}");
    }

    // The world has none of these rows, so the person may name none.
    let verified = verify_plan(&plan).unwrap();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[7; 32]);
    let (world, inputs, authority) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &inputs, &authority);
    assert!(may_name(&evaluator, &values.lists, &mut labels));
    let values = stated(&reference(row(kept, 2)));
    assert!(!may_name(&evaluator, &values.lists, &mut labels));
}

/// The server can return a list without a line that the tab added. The
/// field the tab keeps cannot keep a reference to that line (CLIENT-54).
#[test]
fn a_kept_choice_loses_a_line_missing_from_the_answer() {
    let source = r#"
    import { type Default, handler, pattern, type PatternState, type PerSession, UI }
        from "@commonfabric/pattern-language";
    interface Line { text: string }
    interface List {
        saved: Default<string, "">;
        lines: PerSession<Default<Line[], []>>;
        chosen?: PerSession<Line>;
    }
    const write = handler<void, List>((_, s) => {
        s.saved = "saved";
        s.lines.push({ text: "Milk" });
        s.chosen = s.lines.at(-1);
    });
    const keep = handler<void, List>((_, s) => { s.saved += s.chosen?.text ?? ""; });
    export const ListView = pattern((s: PatternState<List>) => ({ [UI]: <div>
        <button onClick={write(s)}>Write</button>
        <button onClick={keep(s)}>Keep</button>
    </div> }));
    "#;
    let (first, compiled) = draft(source, |_| {});
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let chosen = first.policy.inputs.values().next().unwrap().clone();
    let lines = plan
        .relations
        .iter()
        .find(|(id, def)| def.scope == Scope::PerSession && **id != chosen.relation)
        .unwrap()
        .0;
    for withheld in [true, false] {
        let (mut core, instance) = mount_draft(source, |_| {});
        let event = core.submit(click(instance), 2.).unwrap().event.unwrap();
        let list = ListChange {
            withheld: withheld.then(Label::default),
            ..Default::default()
        };
        let result = SessionResult {
            event: event.id.clone(),
            called: None,
            plan: event.plan,
            changes: TabChanges {
                fields: Some(vec![]),
                kept: vec![(chosen.clone(), Label::default())],
                lists: Some(vec![(*lines, list)]),
                given: vec![],
            },
        };
        let mut frame = settled(2, event.id, Outcome::Committed);
        frame.deltas.push(ConfirmedDelta {
            session: vec![result],
            window: None,
            subscription: 1,
            space_position: 2,
            user_position: None,
            request_id: None,
            policy: None,
            edits: vec![],
        });
        core.frame(frame).unwrap();
        core.tick(3.).unwrap();
        let keep = Gesture {
            binding: 1,
            ..click(instance)
        };
        let sent = core.submit(keep, 4.).unwrap().event.unwrap().session_values;
        assert_eq!(sent.lists[lines].len(), usize::from(withheld));
        let names = sent
            .fields
            .values()
            .any(|value| matches!(*value.value, Value::Reference(_)));
        assert_eq!(names, withheld);
    }
}

/// Only the server runs the verbs that a handler calls. A press waits for an earlier
/// one only if that one can still change a value which the new press reads
/// (CLIENT-53).
#[test]
fn a_press_waits_only_for_a_value_that_it_reads() {
    let source = r#"
    import { type Default, handler, type InstanceRef, pattern, type PatternState,
        type PerSession, UI, type Verb } from "@commonfabric/pattern-language";
    interface Page {
        saved: Default<string, "">;
        draft: PerSession<Default<string, "">>;
        other: PerSession<Default<string, "">>;
        board?: InstanceRef<{ add: Verb<{ text: string }> }>;
    }
    const send = handler<void, Page>((_, s) => {
        const board = s.board;
        if (board) board.add({ text: s.draft });
    });
    const fill = handler<void, Page>((_, s) => { s.FILLED = s.saved; });
    const set = handler<void, Page>((_, s) => { s.SET = "set"; });
    export const ListView = pattern((s: PatternState<Page>) => ({
        set: set(s),
        [UI]: <div>
            <button onClick={send(s)}>Send</button>
            <button onClick={fill(s)}>Fill</button>
        </div>,
    }));
    "#;
    // The first press sends or fills. The browser cannot tell which instance the
    // reference names, and it lacks the saved text.
    for (first, filled, set, waits) in [
        (0, "other", "draft", true),
        (0, "other", "other", false),
        (0, "other", "saved", false),
        (1, "draft", "other", true),
        (1, "other", "other", false),
    ] {
        let source = source.replace("FILLED", filled).replace("SET", set);
        let (mut core, instance) = mount_draft(&source, |_| {});
        core.send_called_values(true);
        let press = |core: &mut BrowserCore, binding, time| {
            let gesture = Gesture {
                binding,
                ..click(instance)
            };
            core.submit(gesture, time).unwrap()
        };
        let earlier = press(&mut core, first, 2.).event.unwrap();
        let next = press(&mut core, 0, 3.);
        let what = (first, filled, set);
        assert_eq!(next.event.is_none(), waits, "{what:?}");
        assert_eq!(next.wait.is_some(), waits, "{what:?}");
        if let Some(wait) = next.wait {
            assert_eq!(wait.earlier, std::slice::from_ref(&earlier.id), "{what:?}");
            core.frame(settled(2, earlier.id, Outcome::Committed))
                .unwrap();
            core.tick(4.).unwrap();
            let gesture = Gesture {
                binding: 0,
                ..click(instance)
            };
            let mode = GestureMode::Commit {
                behind: 0,
                waited: wait.number,
            };
            let again = core.gesture_with(gesture, 5., mode, Ok).unwrap();
            assert!(again.wait.is_none() && again.event.is_some(), "{what:?}");
        }
    }
}

/// A page whose button calls the verb `post` of a board. The same tab has the
/// board open too.
struct BesideBoard {
    board: First,
    plan: ExecutablePlan,
}

impl BesideBoard {
    const PAGE: &str = r#"
    import { handler, type InstanceRef, pattern, type PatternState, UI, type Verb }
        from "@commonfabric/pattern-language";
    interface Page { board?: InstanceRef<{ post: Verb<void> }> }
    const send = handler<void, Page>((_, s) => {
        const board = s.board;
        if (board) board.post();
    });
    export const ListView = pattern((s: PatternState<Page>) => ({
        [UI]: <button onClick={send(s)}>Send</button>,
    }));
    "#;

    /// The verb uses up the draft.
    const BOARD: &str = r#"
    import { type Default, handler, pattern, type PatternState, type PerSession, UI }
        from "@commonfabric/pattern-language";
    interface Board {
        sent: Default<string, "">;
        draft: PerSession<Default<string, "">>;
    }
    const post = handler<void, Board>((_, s) => { s.sent = s.draft; s.draft = "left"; });
    const edit = handler<{ detail: { value: string } }, Board>(({ detail }, s) => {
        s.draft = detail.value;
    });
    export const ListView = pattern((s: PatternState<Board>) => ({
        post: post(s),
        [UI]: <cf-input value={s.draft} oncf-input={edit(s)} />,
    }));
    "#;

    fn new() -> Self {
        let (mut board, compiled) = draft(Self::BOARD, |_| {});
        board.sequence = 2;
        board.subscription.id = 2;
        board.subscription.instance = vec![8; 32];
        Self {
            board,
            plan: decode_executable(&compiled.plan_bytes).unwrap(),
        }
    }

    /// Opens both with a typed draft. `known` says whether the server takes an
    /// event that names others. Returns the mounts of the page and the board.
    fn open(&self, known: bool) -> (BrowserCore, u32, u32) {
        let (mut core, page) = mount_draft(Self::PAGE, |_| {});
        core.first(self.board.clone()).unwrap();
        let mounted = core.tick(1.).unwrap().changes;
        let board = mounted.iter().find_map(|change| match change {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        });
        core.send_called_values(true);
        core.name_unanswered_events(known);
        core.submit(typed(board.unwrap(), "typed"), 2.).unwrap();
        (core, page, board.unwrap())
    }

    /// The verb that the event `id` called left `text` as the draft.
    fn left(&self, id: &[u8], text: &str) -> SessionResult {
        let labels = LabelDictionary::new();
        let mut relations = self.plan.relations.iter();
        let tab = relations.find(|(_, def)| def.scope == Scope::PerSession);
        let (&relation, def) = tab.unwrap();
        let (&field, def) = def.fields.first_key_value().unwrap();
        let text = Datum::new(Value::Text(text.into()), labels.public());
        let value = views::Field::pack(&self.plan, &def.ty, &text, &labels).unwrap();
        SessionResult {
            event: id.to_vec(),
            called: Some([8; 32]),
            plan: self.board.subscription.plan,
            changes: TabChanges {
                fields: Some(vec![(FieldUse { relation, field }, value)]),
                ..Default::default()
            },
        }
    }

    /// The event `id` committed, and the verb left `text` as the draft.
    fn leaves(&self, sequence: u64, id: &[u8], text: &str) -> Frame {
        let mut frame = settled(sequence, id.to_vec(), Outcome::Committed);
        let left = self.left(id, text);
        frame.deltas.push(session_delta(sequence, vec![left]));
        frame
    }
}

/// The text that an event states for a called instance.
fn stated(event: &Event) -> Option<String> {
    let mut fields = event.spare_values.fields.values();
    fields.find_map(|value| match &*value.value {
        Value::Text(text) => Some(String::from_utf16(&text.to_utf16()).unwrap()),
        _ => None,
    })
}

/// The server lacks a value that the event `id` reads.
fn lacking(sequence: u64, id: &[u8]) -> Frame {
    let reason = Reason::plain(ReasonClass::Dependency);
    settled(sequence, id.to_vec(), Outcome::NotRun(reason))
}

fn restated(batch: RenderBatch) -> Vec<Event> {
    let changes = batch.changes.into_iter();
    let events = changes.filter_map(|change| match change {
        Change::Restated { event } => Some(*event),
        _ => None,
    });
    events.collect()
}

/// To a server that fills in what an earlier press left, the next press goes out
/// at once (CLIENT-53). It names the field that the earlier one can still change.
/// If the server lacks the value, the browser sends the same press again with it.
#[test]
fn a_press_names_the_earlier_one_that_it_has_no_answer_to() {
    let beside = BesideBoard::new();
    let open = |known| beside.open(known);

    // A server of an earlier version gets no such event.
    let (mut core, page, _) = open(false);
    let first = core.submit(click(page), 3.).unwrap().event.unwrap();
    let next = core.submit(click(page), 4.).unwrap();
    assert_eq!(next.wait.unwrap().earlier, [first.id]);

    // Text that the person typed after the first press is the newer value.
    let (mut core, page, editor) = open(true);
    core.submit(click(page), 3.).unwrap().event.unwrap();
    core.submit(typed(editor, "newer"), 4.).unwrap();
    let next = core.submit(click(page), 5.).unwrap().event.unwrap();
    assert!(next.session_values.after.is_empty());
    assert_eq!(stated(&next).as_deref(), Some("newer"));

    for (saved, asked_first) in [(true, false), (true, true), (false, false), (false, true)] {
        let what = (saved, asked_first);
        let (mut core, page, _) = open(true);
        let first = core.submit(click(page), 3.).unwrap().event.unwrap();
        let next = core.submit(click(page), 4.).unwrap();
        assert!(next.wait.is_none(), "{what:?}");
        assert!(!next.independent_of.contains(&first.id), "{what:?}");
        let next = next.event.unwrap();
        let [named] = &next.session_values.after[..] else {
            panic!("{:?}", next.session_values.after);
        };
        assert_eq!(named.event, first.id, "{what:?}");
        assert!(named.lists.is_empty(), "{what:?}");
        assert_eq!(named.fields.len(), 1, "{what:?}");

        let answer = |sequence| {
            if saved {
                beside.leaves(sequence, &first.id, "left")
            } else {
                let refused = Outcome::Refused(Reason::plain(ReasonClass::Handler));
                settled(sequence, first.id.clone(), refused)
            }
        };
        let asked = |sequence| lacking(sequence, &next.id);
        let frames = if asked_first {
            [asked(3), answer(4)]
        } else {
            [answer(3), asked(4)]
        };
        let mut again = vec![];
        for (time, frame) in frames.into_iter().enumerate() {
            assert!(again.is_empty(), "{what:?}");
            core.frame(frame).unwrap();
            again.extend(restated(core.tick(5. + time as f64).unwrap()));
        }
        let [again] = &again[..] else {
            panic!("{what:?}: {again:?}");
        };
        assert_eq!(again.id, next.id, "{what:?}");
        assert!(again.session_values.after.is_empty(), "{what:?}");
        let draft = if saved { "left" } else { "typed" };
        assert_eq!(stated(again).as_deref(), Some(draft), "{what:?}");

        // The event names no other one now, so a second refusal is final.
        core.frame(lacking(5, &next.id)).unwrap();
        let batch = core.tick(8.).unwrap();
        let refused = batch.changes.iter().any(
            |change| matches!(change, Change::Refused { event: Some(id), .. } if *id == next.id),
        );
        assert!(refused, "{what:?}");
    }
}

/// The browser asked what became of the earlier press, and got only that it
/// committed. The next press must not use the draft from before it (CLIENT-53).
#[test]
fn a_press_does_not_state_a_draft_that_a_press_without_values_has_used() {
    let refused = Outcome::Refused(Reason::plain(ReasonClass::Handler));
    let beside = BesideBoard::new();
    for (what, outcome, asked, draft) in [
        ("asked", Outcome::Committed, true, None),
        ("undisclosed", Outcome::Undisclosed, true, None),
        // The server says what a verb left in the tab. This one left nothing.
        ("answered", Outcome::Committed, false, Some("typed")),
        ("refused", refused, true, Some("typed")),
    ] {
        let (mut core, page, _) = beside.open(true);
        let first = core.submit(click(page), 3.).unwrap().event.unwrap();
        let next = core.submit(click(page), 4.).unwrap().event.unwrap();
        assert_eq!(next.session_values.after[0].event, first.id, "{what}");
        let frame = settled(3, first.id, outcome);
        core.frame_from_host(frame, vec![], Default::default(), Some(&[asked]))
            .unwrap();
        core.frame(lacking(4, &next.id)).unwrap();
        let again = restated(core.tick(5.).unwrap());
        assert_eq!(again.len(), 1, "{what}");
        assert_eq!(stated(&again[0]).as_deref(), draft, "{what}");
    }
}

/// The server lacks what the second of three presses left. Each later one goes out
/// again with what the one before it left.
#[test]
fn a_press_waits_for_the_values_of_one_that_is_itself_sent_again() {
    let beside = BesideBoard::new();
    let (mut core, page, _) = beside.open(true);
    let ids = [3., 4., 5.].map(|time| {
        let event = core.submit(click(page), time).unwrap().event.unwrap();
        event.id
    });
    let mut next = |time: f64, frame| {
        core.frame(frame).unwrap();
        let events = restated(core.tick(time).unwrap()).into_iter();
        let events = events.map(|event| (event.id.clone(), stated(&event).unwrap()));
        events.collect::<Vec<_>>()
    };
    assert_eq!(next(6., lacking(3, &ids[2])), []);
    assert_eq!(next(7., lacking(4, &ids[1])), []);
    let again = next(8., beside.leaves(5, &ids[0], "first"));
    assert_eq!(again, [(ids[1].clone(), "first".to_string())]);
    let again = next(9., beside.leaves(6, &ids[1], "second"));
    assert_eq!(again, [(ids[2].clone(), "second".to_string())]);
}

/// One frame can answer several presses. What the last of them left counts, in the
/// order of the presses, whatever their identifiers and outcomes are.
#[test]
fn a_press_gets_what_the_last_of_several_answered_presses_left() {
    let beside = BesideBoard::new();
    let count = |id: &[u8]| id[id.len() - 8];
    let mut drafts = vec![];
    for (what, first_outcome) in [
        ("committed", Outcome::Committed),
        ("undisclosed", Outcome::Undisclosed),
    ] {
        let (mut core, page, _) = beside.open(true);
        let press = |core: &mut BrowserCore| {
            let pressed = core.submit(click(page), 3.).unwrap();
            pressed.event.unwrap().id
        };
        // The lowest byte of the number comes first in an identifier, so the one
        // of press 256 sorts before the one of press 255.
        let mut sequence = 2;
        let mut first = press(&mut core);
        while count(&first) != 255 {
            sequence += 1;
            core.frame(beside.leaves(sequence, &first, "typed"))
                .unwrap();
            core.tick(3.).unwrap();
            first = press(&mut core);
        }
        let second = press(&mut core);
        assert!(second < first);
        let third = press(&mut core);

        let mut results = vec![beside.left(&second, "second")];
        if matches!(first_outcome, Outcome::Committed) {
            results.insert(0, beside.left(&first, "first"));
        }
        let mut frame = settled(sequence + 1, first, first_outcome);
        let next = settled(sequence + 1, second, Outcome::Committed);
        frame.settlements.extend(next.settlements);
        frame.deltas.push(session_delta(sequence + 1, results));
        core.frame(frame).unwrap();
        core.frame(lacking(sequence + 2, &third)).unwrap();
        let again = restated(core.tick(4.).unwrap());
        assert_eq!(again.len(), 1, "{what}");
        drafts.push((what, stated(&again[0])));
    }
    let second = Some("second".to_string());
    assert_eq!(
        drafts,
        [("committed", second.clone()), ("undisclosed", second)]
    );
}

/// The next connection can be to an earlier server, which reads no event that names
/// others. Each such event is stated again, at once or with the answer that it needs.
#[test]
fn an_earlier_server_gets_the_values_of_an_event_that_named_others() {
    let beside = BesideBoard::new();
    for (answered, called_values) in [(true, true), (false, true), (true, false)] {
        let what = (answered, called_values);
        let (mut core, page, _) = beside.open(true);
        let first = core.submit(click(page), 3.).unwrap().event.unwrap();
        let next = core.submit(click(page), 4.).unwrap().event.unwrap();
        let mut answer = Some(beside.leaves(3, &first.id, "left"));
        if answered {
            core.frame(answer.take().unwrap()).unwrap();
            assert!(restated(core.tick(5.).unwrap()).is_empty(), "{what:?}");
        }
        core.send_called_values(called_values);
        core.name_unanswered_events(false);
        let mut again = restated(core.tick(6.).unwrap());
        assert_eq!(again.len(), usize::from(answered), "{what:?}");
        if let Some(answer) = answer {
            core.frame(answer).unwrap();
            again = restated(core.tick(7.).unwrap());
        }
        assert_eq!(again.len(), 1, "{what:?}");
        assert_eq!(again[0].id, next.id, "{what:?}");
        assert!(again[0].session_values.after.is_empty(), "{what:?}");
        let draft = called_values.then_some("left");
        assert_eq!(stated(&again[0]).as_deref(), draft, "{what:?}");
    }
}

/// The browser does not know what a called verb uses. A press after one that calls
/// it and still waits therefore keeps its place (CLIENT-141).
#[test]
fn a_press_stays_behind_a_waiting_press_that_calls_an_instance() {
    let source = r#"
    import { type Default, handler, type InstanceRef, pattern, type PatternState,
        type PerSession, UI, type Verb } from "@commonfabric/pattern-language";
    interface Page {
        count: Default<number, 0>;
        draft: PerSession<Default<string, "">>;
        board?: InstanceRef<{ add: Verb<{ text: string }> }>;
    }
    const send = handler<void, Page>((_, s) => {
        const board = s.board;
        if (board) board.add({ text: s.draft });
    });
    const count = handler<void, Pick<Page, "count">>((_, s) => { s.count = s.count + 1; });
    const set = handler<void, Page>((_, s) => { s.draft = "set"; });
    export const ListView = pattern((s: PatternState<Page>) => ({
        set: set(s),
        [UI]: <div>
            <button onClick={send(s)}>Send</button>
            <button onClick={count(s)}>Count</button>
        </div>,
    }));
    "#;
    let (mut core, instance) = mount_draft(source, |_| {});
    core.send_called_values(true);
    let press = |core: &mut BrowserCore, binding, time| {
        let gesture = Gesture {
            binding,
            ..click(instance)
        };
        core.submit(gesture, time).unwrap()
    };
    let first = press(&mut core, 0, 2.).event.unwrap();
    // Nothing waits yet, so this one goes out behind the first.
    assert!(press(&mut core, 1, 3.).event.is_some());
    let held = press(&mut core, 0, 4.).wait.unwrap();
    assert_eq!(held.earlier, [first.id]);
    let later = press(&mut core, 1, 5.).wait.unwrap();
    assert_eq!(later.earlier, [held.id]);
}

/// The result for the event's own instance has what its handler changed and what a
/// called verb did. Only the latter can be data that the space stores (CLIENT-53).
#[test]
fn an_event_names_only_the_fields_that_a_called_verb_wrote() {
    let source = r#"
    import { type Default, handler, type InstanceRef, pattern, type PatternState,
        type PerSession, UI, type Verb } from "@commonfabric/pattern-language";
    interface Page {
        draft: PerSession<Default<string, "">>;
        state: PerSession<Default<string, "">>;
        board?: InstanceRef<{ add: Verb<{ text: string }> }>;
    }
    const send = handler<void, Page>((_, s) => {
        const board = s.board;
        if (board) board.add({ text: s.draft + s.state });
        s.draft = "";
    });
    const set = handler<void, Page>((_, s) => { s.state = "set"; });
    export const ListView = pattern((s: PatternState<Page>) => ({
        set: set(s),
        [UI]: <button onClick={send(s)}>Send</button>,
    }));
    "#;
    let plan = decode_executable(&compile_pattern(source).plan_bytes).unwrap();
    let (mut core, instance) = mount_draft(source, |_| {});
    core.send_called_values(true);
    let labels = LabelDictionary::new();
    let event = core.submit(click(instance), 2.).unwrap().event.unwrap();
    assert!(event.spare_values.given.is_empty());
    let relations = plan.relations.iter();
    let mut tab = relations.filter(|(_, def)| def.scope == Scope::PerSession);
    let (&relation, def) = tab.next().unwrap();
    let slots = def.fields.keys().map(|&field| FieldUse { relation, field });
    let slots: Vec<_> = slots.collect();
    let left = slots.iter().map(|slot| {
        let text = Datum::new(Value::Text("left".into()), labels.public());
        let ty = &def.fields[&slot.field].ty;
        let value = views::Field::pack(&plan, ty, &text, &labels).unwrap();
        (slot.clone(), value)
    });
    let left = left.collect::<Vec<_>>();
    assert_eq!(left.len(), 2);
    let result = SessionResult {
        event: event.id.clone(),
        called: Some(event.instance.as_slice().try_into().unwrap()),
        plan: event.plan,
        changes: TabChanges {
            fields: Some(left),
            given: vec![slots[1].clone()],
            ..Default::default()
        },
    };
    let mut frame = settled(2, event.id, Outcome::Committed);
    frame.deltas.push(session_delta(2, vec![result]));
    core.frame(frame).unwrap();
    core.tick(3.).unwrap();
    let next = core.submit(click(instance), 4.).unwrap().event.unwrap();
    let own = <[u8; 32]>::try_from(next.instance.as_slice()).unwrap();
    let given = [(own, [slots[1].clone()].into())].into();
    assert_eq!(next.spare_values.given, given);
}

/// CLIENT-53: the server states for a press what the tab would have stated with the
/// answer to an earlier one. That includes the fields that a called verb wrote.
#[test]
fn an_answer_states_the_fields_that_a_called_verb_wrote() {
    let (called, own) = ([1; 32], [2; 32]);
    let field = |field| FieldUse {
        relation: RelationId(1),
        field: FieldId(field),
    };
    let mut values = commonfabric_core_exec::client::TabValues {
        given: [(called, [field(1)].into())].into(),
        ..Default::default()
    };
    let result = SessionResult {
        event: vec![],
        called: Some(called),
        plan: PlanHash([3; 32]),
        changes: TabChanges {
            given: vec![field(2)],
            ..Default::default()
        },
    };
    let mut labels = LabelDictionary::new();
    let earlier = commonfabric_core_exec::client::Unanswered::default();
    let plans = Default::default();
    let filled = values.answer(&earlier, &[result], (own, own), 0, &plans, &mut labels);
    filled.unwrap();
    assert_eq!(values.given, [(called, [field(1), field(2)].into())].into());
}

/// CLIENT-54: the page lacks the stored text that the button reads, so the value
/// of the draft comes with the outcome. Text that the person typed after the
/// press stays, whether they typed it before that outcome, or before the rows
/// that follow it later.
#[test]
fn text_typed_after_a_press_replaces_what_the_press_left_in_the_tab() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    type Draft = { draft: PerSession<Default<string, "">> };
    type List = Draft & { saved: Default<string, ""> };
    const edit = handler<{ detail: { value: string } }, Draft>(({ detail }, s) => {
        s.draft = detail.value;
    });
    const append = handler<void, List>((_, s) => { s.draft += s.saved; });
    export const ListView = pattern((s: PatternState<List>) => ({
        [UI]: <div>
            <cf-input value={s.draft} oncf-input={edit(s)} />
            <button onClick={append(s)}>Append</button>
        </div>
    }));
    "#;
    let plan = decode_executable(&compile_pattern(source).plan_bytes).unwrap();
    let press = |core: &mut BrowserCore, instance, time| {
        let gesture = Gesture {
            binding: 1,
            ..click(instance)
        };
        core.submit(gesture, time).unwrap().event.unwrap()
    };
    let sent = |event: Event| {
        event
            .session_values
            .fields
            .into_values()
            .next()
            .unwrap()
            .value
    };
    let labels = LabelDictionary::new();
    let text = |text: &str| Datum::new(Value::Text(text.into()), labels.public());

    for typed_before_the_outcome in [true, false] {
        let (mut core, instance) = mount_draft(source, |_| {});
        core.submit(typed(instance, "Milk"), 2.).unwrap();
        let event = press(&mut core, instance, 3.);
        let (key, field) = event.session_values.fields.keys().next().unwrap();
        let ty = &plan.relations[&key.relation].fields[field].ty;
        let slot = FieldUse {
            relation: key.relation,
            field: *field,
        };
        let left = views::Field::pack(&plan, ty, &text("Saved"), &labels).unwrap();
        let change = session_change(2, &event, slot, left);
        let mut frame = settled(2, event.id, Outcome::Committed);
        frame.deltas.push(change);

        if typed_before_the_outcome {
            core.submit(typed(instance, "Eggs"), 4.).unwrap();
        }
        core.frame(frame).unwrap();
        core.tick(5.).unwrap();
        if !typed_before_the_outcome {
            let next = press(&mut core, instance, 6.);
            assert_eq!(sent(next), text("Saved").value);
            core.submit(typed(instance, "Eggs"), 7.).unwrap();
            core.frame(Frame {
                sequence: 3,
                plans: vec![],
                settlements: vec![],
                deltas: vec![session_delta(2, vec![])],
            })
            .unwrap();
            core.tick(8.).unwrap();
        }
        // Reopening this view and reconnecting the whole tab must both
        // keep the later edit, even if the earlier press has just settled.
        assert!(core.resume_view(2).is_none());
        let (id, fields) = core.resume_view(1).unwrap();
        assert_eq!(id, 1);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields.values().next().unwrap().value, text("Eggs").value);
        assert_eq!(core.resume_session(), [(id, fields)]);
        let next = press(&mut core, instance, 9.);
        assert_eq!(sent(next), text("Eggs").value);
    }
}

/// A reply that leaves one value in the tab of the press.
pub(super) fn session_change(
    sequence: u64,
    event: &Event,
    slot: FieldUse,
    left: views::Field,
) -> ConfirmedDelta {
    session_delta(
        sequence,
        vec![SessionResult {
            event: event.id.clone(),
            called: None,
            plan: event.plan,
            changes: TabChanges {
                fields: Some(vec![(slot, left)]),
                ..Default::default()
            },
        }],
    )
}

fn session_delta(sequence: u64, session: Vec<SessionResult>) -> ConfirmedDelta {
    ConfirmedDelta {
        session,
        window: None,
        subscription: 1,
        space_position: sequence,
        user_position: None,
        request_id: None,
        policy: None,
        edits: vec![],
    }
}

#[test]
fn optional_item_does_not_block_local_typing() {
    assert_local_typing(submit_draft(SESSION_LIST).unwrap());
}

/// SESSION_LIST with another type for `minted`, a stored field that this page
/// lacks.
fn with_counter(ty: &str) -> String {
    SESSION_LIST
        .replace(
            "type PerSession,",
            "type PerSession, type PerUser, type Confidential, type CurrentPrincipal,",
        )
        .replace("minted: Default<number, 0>", &format!("minted: {ty}"))
}

/// The state type of the handler has the counter, and the handler does not use
/// it.
#[test]
fn an_unused_counter_that_the_page_lacks_does_not_block_local_typing() {
    for ty in [
        "number",
        "PerUser<number>",
        r#"PerUser<Confidential<number, readonly [{
          type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
        }]>>"#,
    ] {
        assert_local_typing(submit_draft(&with_counter(ty)).unwrap());
    }
}

#[test]
fn using_a_counter_that_the_page_lacks_requires_the_server() {
    for ty in ["number", "PerUser<number>", "PerUser<Default<number, 0>>"] {
        for edit in [
            "if (s.minted === 0) s.draft = detail.value;",
            "s.minted = 1; s.draft = detail.value;",
        ] {
            let source = with_counter(ty).replace("s.draft = detail.value;", edit);
            let submission = submit_draft(&source).unwrap();
            assert!(submission.event.is_some(), "{ty} {edit}");
            assert!(
                !submission.render.changes.iter().any(
                    |c| matches!(c, Change::SetHole { value, .. } if *value.value == Value::Text("Milk".into()))
                ),
                "{ty} {edit}"
            );
        }
    }
}

/// CLIENT-53: a new connection does not change what the tab holds.
#[test]
fn a_session_value_is_sent_after_the_tab_connects_again() {
    let source = r#"
    import {
      type Default, handler, pattern, type PatternState, type PerSession, UI,
    } from "@commonfabric/pattern-language";
    type List = { draft: PerSession<Default<string, "">>; kept: Default<string, ""> };
    const edit = handler<void, Pick<List, "draft">>((_, s) => { s.draft = "Milk"; });
    const keep = handler<void, List>((_, s) => { s.kept = s.draft; });
    export const ListView = pattern((s: PatternState<List>) => ({
        [UI]: <div><button onClick={edit(s)}>{s.draft}</button><button onClick={keep(s)}>Keep</button></div>,
    }));
    "#;
    let (mut first, _) = draft(source, |_| {});
    let mut core = BrowserCore::default();
    core.first(first.clone()).unwrap();
    let mounted = |batch: RenderBatch| {
        let mut changes = batch.changes.iter();
        changes.find_map(|change| match change {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
    };
    let instance = mounted(core.tick(1.).unwrap()).unwrap();
    assert_draft(core.submit_with(click(instance), 2., Ok).unwrap(), "Milk");

    core.reconnect();
    first.sequence += 1;
    first.request_id += 1;
    first.session.id = vec![2];
    core.first(first).unwrap();
    let instance = mounted(core.tick(3.).unwrap()).unwrap_or(instance);
    let keep = Gesture {
        binding: 1,
        ..click(instance)
    };
    let event = core.submit_with(keep, 4., Ok).unwrap().event.unwrap();
    let mut values = event.session_values.fields.values();
    assert!(values.any(|value| *value.value == Value::Text("Milk".into())));
}

/// A page sends its drafts with an event. The space holds the other fields of
/// the session as the instance was created with them.
#[test]
fn a_run_tells_what_the_session_sent_from_what_the_space_stores() {
    let mut app = json::App::new(
        r#"
    import {handler, pattern, type Default, type PatternState, type PerSession}
        from "@commonfabric/pattern-language";
    type State = {
        draft: PerSession<Default<string, "">>;
        note: PerSession<Default<string, "">>;
    };
    const copy = handler<void, State>((_, s) => { s.note = s.draft; });
    const clear = handler<void, State>((_, s) => { s.note = ""; });
    export default pattern((s: PatternState<State>) => ({
        draft: s.draft, note: s.note, copy: copy(s), clear: clear(s),
    }));
    "#,
    );
    let sent = |name| [(name, Value::Text("Milk".into()))];
    assert!(!app.reads_stored("copy", &sent("draft")));
    assert!(app.reads_stored("copy", &sent("note")));
    assert!(app.reads_stored("copy", &[]));
    assert!(!app.reads_stored("clear", &[]));
}

/// Types into a page whose saved plan passes an unused counter to the handler,
/// as plans of earlier compilers do. The source reads the counter. The edited
/// plan has a constant in place of the read, and the counter stays an input.
fn submit_with_kept_counter(ty: &str) -> Result<Submission, Refusal> {
    let source = r#"
    import {
      type Confidential, type CurrentPrincipal, type Default, handler, pattern, type PatternState,
      type PerSession, type PerUser, UI,
    } from "@commonfabric/pattern-language";
    type List = {
        draft: PerSession<Default<string, "">>;
        minted: TYPE;
    };
    const edit = handler<{ detail: { value: string } }, List>(({ detail }, s) => {
        const next = s.minted + 1;
        s.draft = detail.value;
    });
    export const ListView = pattern((s: PatternState<List>) => ({
        [UI]: <cf-input value={s.draft} oncf-input={edit(s)} />
    }));
    "#
    .replace("TYPE", ty);
    let (mut core, instance) = mount_draft(&source, |plan| {
        let handler = plan.handlers.values_mut().next().unwrap();
        assert_eq!(handler.state.len(), 2);
        let function = &mut plan.functions[handler.function.0 as usize];
        let mut counter = None;
        let instructions = &mut function.body.instructions;
        let one = instructions.iter().find_map(|i| match &i.operation {
            Operation::Constant { constant } => Some(*constant),
            _ => None,
        });
        for instruction in instructions {
            if let Operation::FieldGet { reference } = instruction.operation {
                assert_eq!(counter.replace(reference), None);
                let constant = one.unwrap();
                instruction.operation = Operation::Constant { constant };
            }
        }
        let counter = counter.expect("the source reads the counter");
        assert!(handler.state.contains_key(&ParameterId(counter.0)));
        let body = format!("{:?}", function.body);
        assert!(!body.contains(&format!("{counter:?}")), "{body}");
        handler.effects.reads.through_parameters.clear();
        function.effects.reads.through_parameters.clear();
        for template in plan.templates.values_mut() {
            if let TemplateNode::Component { events, .. } | TemplateNode::Element { events, .. } =
                &mut template.root
            {
                for event in events.values_mut() {
                    event.prediction = Prediction::SessionLocal;
                }
            }
        }
        if let Err(rejection) = commonfabric_core_verify::verify_plan(plan) {
            panic!("The edited plan is refused: {rejection:?}");
        }
    });
    core.submit_with(typed(instance, "Milk"), 2., Ok)
}

#[test]
fn a_saved_plan_with_an_unused_input_types_locally_only_when_the_input_has_a_public_default() {
    assert_local_typing(submit_with_kept_counter("PerUser<Default<number, 0>>").unwrap());
    for ty in [
        "PerUser<number>",
        r#"PerUser<Confidential<Default<number, 0>, readonly [{
          type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
        }]>>"#,
    ] {
        assert!(
            matches!(submit_with_kept_counter(ty), Err(Refusal::Unavailable)),
            "{ty}"
        );
    }
}

/// An answer in memory keeps its labels. The viewer and the display must
/// both still have their rights when the answer is released (CLIENT-144).
#[test]
fn a_lost_session_answer_is_checked_with_current_access() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    let reader = Atom::User("other".into());
    let label = Label {
        confidentiality: vec![vec![reader.clone()]],
        ..Default::default()
    };
    let slot = FieldUse {
        relation: REL,
        field: KEY,
    };
    let mut labels = LabelDictionary::new();
    let value = Datum::new(Value::Int(3), labels.intern(label).unwrap());
    let ty = &plan.relations[&REL].fields[&KEY].ty;
    let packed = views::Field::pack(&plan, ty, &value, &labels).unwrap();
    let result = SessionResult {
        event: vec![1],
        called: None,
        plan: first.subscription.plan,
        changes: TabChanges {
            fields: Some(vec![(slot, packed)]),
            ..Default::default()
        },
    };
    for (viewer, display) in [(true, true), (false, true), (true, false)] {
        first.policy.access.facts = Vec::from_iter(viewer.then_some(reader.clone()));
        first.policy.access.display = Vec::from_iter(display.then_some(reader.clone()));
        let release = release::Release {
            plan: &verified,
            policy: &first.policy,
            session: &first.session,
        };
        let decision = release.may_hold(&result);
        if viewer && display {
            decision.unwrap();
        } else {
            assert!(matches!(decision, Err(Refusal::Denied(_))));
        }
    }
}

/// Exercises the row and label checks without a limit from the wire format.
fn delivery(told: Told) -> ListDelivery {
    ListDelivery {
        told,
        bytes: |_| Some(0),
    }
}

/// CLIENT-54: a later event carries the value without its label, so a value
/// goes to the tab only if every read of its field adds the same clauses again.
#[test]
fn a_session_value_is_returned_only_if_its_field_declares_its_label() {
    use commonfabric_core_exec::runtime::{Change, Run, Staged};
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut private = |name: &str| {
        let confidentiality = vec![vec![Atom::User(name.into())]];
        let label = Label {
            confidentiality,
            ..Default::default()
        };
        labels.intern(label).unwrap()
    };
    let (ada, ben) = (private("Ada"), private("Ben"));
    let instance = [9; 32];
    for (declared, label, returned) in [
        (&public, &public, true),
        (&ada, &public, true),
        (&ada, &ada, true),
        (&public, &ada, false),
        (&ben, &ada, false),
    ] {
        let mut world = world(&labels);
        world.field_labels.insert((REL, KEY), declared.clone());
        let value = Datum::new(Value::Int(3), label.clone());
        let write = Staged {
            bound_verbs: Default::default(),
            text: None,
            change: Change::Set(session_key(instance, REL, 0), KEY, value),
            destination: Destination::Field(REL, KEY),
            site: InstructionSite {
                function: FunctionId(0),
                block_path: vec![],
                instruction: 0,
            },
            label: public.clone(),
        };
        let run = Run {
            branch_label: public.clone(),
            result: Ok(Datum::new(Value::Undefined, public.clone())),
            changes: vec![write],
            observations: Default::default(),
            fuel_used: 0,
            fuel_label: public.clone(),
            bound: None,
        };
        let mut told = |told| {
            tab_changes(
                &plan,
                &Ran::once(&HANDLER, &run),
                &world,
                (instance, 0),
                &mut labels,
                delivery(told),
            )
        };
        let values = told(Told::Nothing).and_then(|changes| changes.fields);
        assert_eq!(
            values.map(|values| values.len()),
            returned.then_some(1),
            "{label:?} in a field that declares {declared:?}"
        );
        // Who may know the label learns that the tab keeps its own value.
        let changes = told(Told::Rows).unwrap();
        assert_eq!(changes.fields.unwrap().len(), usize::from(returned));
        let [kept] = &changes.kept[..] else {
            assert!(returned && changes.kept.is_empty());
            continue;
        };
        let cause = labels.resolve(label).unwrap();
        assert_eq!(kept.1.confidentiality, cause.confidentiality());
        assert_eq!((kept.0.relation, kept.0.field), (REL, KEY));
    }
}

/// CLIENT-53: the server keeps a pattern reference without its bound inputs, so a
/// later call finds the field unavailable. It must not find the value before.
#[test]
fn a_called_verb_that_sets_a_pattern_reference_replaces_the_kept_value() {
    use commonfabric_core_exec::{
        client::called_writes,
        runtime::{Change, Staged},
    };
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let labels = LabelDictionary::new();
    let instance = [9; 32];
    let write = |value| Staged {
        bound_verbs: Default::default(),
        text: None,
        change: Change::Set(
            session_key(instance, REL, 0),
            KEY,
            Datum::new(value, labels.public()),
        ),
        destination: Destination::Field(REL, KEY),
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        label: labels.public(),
    };
    let pattern = commonfabric_core_exec::Reference::Pattern {
        use_id: SubPlanUseId(1),
        bindings: Default::default(),
    };
    let changes = [write(Value::Int(3)), write(Value::Reference(pattern))];
    for (count, reason) in [(1, None), (2, Some(UnavailableReason::Refused))] {
        let kept = called_writes(&plan, &changes[..count], instance, 0, &labels).unwrap();
        let [kept] = kept.values().collect::<Vec<_>>()[..] else {
            panic!("one field");
        };
        assert_eq!((kept.reason, kept.value.is_none()), (reason, count == 2));
    }
}

/// A selection supplies a complete record in `detail`. It keeps its fields
/// when an event carrying just one value would wrap that value in a record.
#[test]
fn a_selection_delivers_all_four_fields_or_sends_nothing() {
    let source = r#"
import { handler, pattern, type PatternState, type Default, UI } from "@commonfabric/pattern-language";
type State = { start: Default<number, 0> };
type Range = { from: number; to: number; version: number; hasUnconfirmedBefore: boolean };
const select = handler<{ detail: Range }, State>(({ detail }, s) => {
  s.start = detail.from;
});
export const ListView = pattern((s: PatternState<State>) => ({
  [UI]: <cf-code-editor oncf-selection-change={select(s)} />,
}));"#;
    let (mut core, instance) = mount_draft(source, |_| {});
    let number = |n| Literal::Number {
        value: Number::new(n),
    };
    let select = |omit: &str| Gesture {
        event_type: "cf-selection-change".into(),
        payload: [
            ("from", number(2.)),
            ("to", number(5.)),
            ("version", number(8.)),
            ("hasUnconfirmedBefore", Literal::Bool { value: true }),
        ]
        .into_iter()
        .filter(|(name, _)| *name != omit)
        .map(|(name, value)| (name.into(), GesturePayload::Literal(value)))
        .collect(),
        ..click(instance)
    };
    for field in SELECTION {
        assert!(matches!(
            core.submit(select(field), 2.),
            Err(Refusal::Unavailable)
        ));
    }
    let event = core.submit(select(""), 3.).unwrap().event.unwrap();
    let Value::Record(fields) = &*event.arguments[&0].value else {
        panic!("the selection is a record");
    };
    assert_eq!(fields.len(), 4);
    assert_eq!(*fields[&0].value, Value::Number(Number::new(2.)));
    assert_eq!(*fields[&1].value, Value::Bool(true));
    assert_eq!(*fields[&2].value, Value::Number(Number::new(5.)));
    assert_eq!(*fields[&3].value, Value::Number(Number::new(8.)));
}

/// CLIENT-143: who learns of a new row learns that the run came to its creation.
/// The answer says neither which row that is nor where the run created it if the
/// condition is private and the list does not say so.
#[test]
fn a_tab_learns_of_a_new_row_only_if_its_list_declares_what_decided_it() {
    use commonfabric_core_exec::runtime::{Change, Run, Staged};
    use commonfabric_core_kernel::TimedLabel;
    use commonfabric_core_store::schema::projection::Place;
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut private = |name: &str| {
        let confidentiality = vec![vec![Atom::User(name.into())]];
        let label = Label {
            confidentiality,
            ..Default::default()
        };
        labels.intern(label).unwrap()
    };
    let (ada, ben) = (private("Ada"), private("Ben"));
    let instance = [9; 32];
    let id = mint(
        &SpaceIdentity::new(&[7; 32]),
        &Cause::Created {
            ingress: 1,
            ordinal: 0,
            site: SiteId([4; 32]),
        },
    );
    let made = Creation {
        site: SiteId([4; 32]),
        ordinal: 0,
        place: Some(Place::new([6; 32])),
    };
    let key = RowKey { relation: REL, id };
    for (declared, label, told) in [
        (&public, &public, true),
        (&ada, &public, true),
        (&ada, &ada, true),
        (&public, &ada, false),
        (&ben, &ada, false),
    ] {
        let mut world = world(&labels);
        world.existence.insert(REL, declared.clone());
        let staged = |change, label: &TimedLabel| Staged {
            bound_verbs: Default::default(),
            text: None,
            change,
            destination: Destination::Membership(REL),
            site: InstructionSite {
                function: FunctionId(0),
                block_path: vec![],
                instruction: 0,
            },
            label: label.clone(),
        };
        let row = |value| Row {
            existence: public.clone(),
            fields: [(KEY, Datum::new(Value::Int(value), public.clone()))].into(),
        };
        let mut run = Run {
            branch_label: label.clone(),
            result: Ok(Datum::new(Value::Undefined, public.clone())),
            changes: vec![staged(Change::Create(key.clone(), row(3)), label)],
            observations: Default::default(),
            fuel_used: 0,
            fuel_label: public.clone(),
            bound: None,
        };
        run.observations.allocations.insert(id, made);
        // A public change after it would say how many rows there are.
        run.changes
            .push(staged(Change::Remove(key.clone()), &public));
        let owner = (instance, 0);
        let changes = tab_changes(
            &plan,
            &Ran::once(&HANDLER, &run),
            &world,
            owner,
            &mut labels,
            delivery(Told::Places),
        )
        .unwrap();
        let [(REL, list)] = &changes.lists.unwrap()[..] else {
            panic!("one list");
        };
        assert_eq!(list.withheld.is_none(), told, "{label:?} in {declared:?}");
        if told {
            let [ListStep::Put { place, fields, .. }, ListStep::Remove { .. }] = &list.steps[..]
            else {
                panic!("{:?}", list.steps);
            };
            assert_eq!((*place, fields.len()), (ListPlace::New(made), 1));
        } else {
            // Who may not know the condition does not learn of the change either.
            let cause = labels.resolve(label).unwrap();
            let withheld = list.withheld.as_ref().unwrap();
            assert_eq!(withheld.confidentiality, cause.confidentiality());
            assert_eq!((&list.label, &list.steps[..]), (&Label::default(), &[][..]));
        }
        // A session with limits does not learn on what the handler branched.
        let limited = tab_changes(
            &plan,
            &Ran::once(&HANDLER, &run),
            &world,
            owner,
            &mut labels,
            delivery(Told::Rows),
        );
        let step = limited.unwrap().lists.unwrap()[0].1.steps.first().cloned();
        let without = Creation {
            place: None,
            ..made
        };
        assert!(
            !told
                || matches!(step, Some(ListStep::Put { place, .. })
            if place == ListPlace::New(without))
        );
        // A page without the feature gets no list at all.
        let older = tab_changes(
            &plan,
            &Ran::once(&HANDLER, &run),
            &world,
            owner,
            &mut labels,
            delivery(Told::Nothing),
        );
        assert!(older.is_none_or(|changes| changes.lists.is_none()));
    }
}

/// CLIENT-53: an answer can say that a row has a new value and not which one. A
/// later press must not state the value from before it.
#[test]
fn a_list_with_a_value_that_an_answer_withholds_is_named_without_its_rows() {
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let reads = &mut plan.handlers.get_mut(&HANDLER).unwrap().effects.reads;
    reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let (sender, own) = ([7; 32], [8; 32]);
    let number = |value| Datum::new(Value::Int(value), public.clone());
    let row = commonfabric_core_exec::client::tab_lists::TabRow {
        id: Id::from_bytes([1; 32]),
        fields: [(KEY, number(1))].into(),
    };
    let named = Unanswered {
        event: b"first".to_vec(),
        lists: [(sender, REL)].into(),
        ..Default::default()
    };
    let ty = &plan.relations[&REL].fields[&KEY].ty;
    let new = views::Field::pack(&plan, ty, &number(2), &labels).unwrap();
    let hash = PlanHash([3; 32]);
    for (value, left) in [
        (ListValue::Stated(new), Some(number(2))),
        (ListValue::Withheld(Label::default()), None),
    ] {
        let step = ListStep::Put {
            id: [1; 32],
            place: ListPlace::Kept,
            fields: vec![(KEY, value)],
        };
        let list = ListChange {
            steps: vec![step],
            ..Default::default()
        };
        let result = SessionResult {
            event: named.event.clone(),
            called: None,
            plan: hash,
            changes: TabChanges {
                lists: Some(vec![(REL, list)]),
                ..Default::default()
            },
        };
        let mut values = TabValues::default();
        let before = [(REL, Some(vec![row.clone()]))].into();
        values.called.insert(sender, before);
        let plans = [(hash, &plan)].into();
        values
            .answer(&named, &[result], (sender, own), 0, &plans, &mut labels)
            .unwrap();
        let rows = values.called[&sender][&REL].as_ref();
        let rows = rows.map(|rows| rows[0].fields[&KEY].clone());
        assert_eq!(rows, left);
    }
}

/// CLIENT-143: a value carries the label of what decided to set it, also if it
/// is a constant. Two lists that one place in the handler fills count their rows
/// together.
#[test]
fn a_private_condition_shows_neither_in_a_constant_nor_in_another_list() {
    use commonfabric_core_exec::runtime::{Change, Run, Staged};
    const OTHER: RelationId = RelationId(0x7777);
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let other = plan.relations[&REL].clone();
    plan.relations.insert(OTHER, other);
    let effects = &mut plan.handlers.get_mut(&HANDLER).unwrap().effects;
    effects.creates.insert(OTHER);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let ada = Label {
        confidentiality: vec![vec![Atom::User("Ada".into())]],
        ..Default::default()
    };
    let private = labels.intern(ada.clone()).unwrap();
    let mut world = world(&labels);
    world.existence.insert(OTHER, private.clone());
    for field in plan.relations[&OTHER].fields.keys() {
        world.field_labels.insert((OTHER, *field), public.clone());
    }
    let site = SiteId([4; 32]);
    let key = |relation, ordinal| RowKey {
        relation,
        id: mint(
            &SpaceIdentity::new(&[7; 32]),
            &Cause::Created {
                ingress: 1,
                ordinal,
                site,
            },
        ),
    };
    let staged = |relation, change, label: &commonfabric_core_kernel::TimedLabel| Staged {
        bound_verbs: Default::default(),
        text: None,
        change,
        destination: Destination::Membership(relation),
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        label: label.clone(),
    };
    let run = |changes| Run {
        branch_label: private.clone(),
        result: Ok(Datum::new(Value::Undefined, public.clone())),
        changes,
        observations: Default::default(),
        fuel_used: 0,
        fuel_label: public.clone(),
        bound: None,
    };
    let mut told = |run: &Run| {
        let owner = ([9; 32], 0);
        let changes = tab_changes(
            &plan,
            &Ran::once(&HANDLER, run),
            &world,
            owner,
            &mut labels,
            delivery(Told::Rows),
        );
        changes.unwrap().lists.unwrap()
    };
    let of = |lists: &ListChanges, id| lists.iter().find(|(of, _)| *of == id).unwrap().1.clone();

    let constant = Datum::new(Value::Int(1), private.clone());
    let set = Change::Set(key(REL, 0), KEY, constant);
    let list = of(&told(&run(vec![staged(REL, set, &private)])), REL);
    let withheld = vec![(KEY, ListValue::Withheld(ada.clone()))];
    let [ListStep::Put { place, fields, .. }] = &list.steps[..] else {
        panic!("{:?}", list.steps);
    };
    assert_eq!((*place, fields), (ListPlace::Kept, &withheld));

    // The list that everybody may count gets a row only by a private condition.
    // The other one declares it, but its ordinals would tell the number.
    let row = Row {
        existence: public.clone(),
        fields: [(KEY, Datum::new(Value::Int(3), public.clone()))].into(),
    };
    let mut both = run(vec![
        staged(REL, Change::Create(key(REL, 0), row.clone()), &private),
        staged(OTHER, Change::Create(key(OTHER, 1), row), &private),
    ]);
    for (relation, ordinal) in [(REL, 0), (OTHER, 1)] {
        let made = Creation {
            site,
            ordinal,
            place: None,
        };
        let id = key(relation, ordinal).id;
        both.observations.allocations.insert(id, made);
    }
    let lists = told(&both);
    for id in [REL, OTHER] {
        let list = of(&lists, id);
        assert_eq!(list.withheld.as_ref(), Some(&ada), "{id:?}");
        assert!(list.steps.is_empty() && list.label == Label::default());
    }

    // The encoder counts labels, row references and positions too. If it
    // cannot give a size, the answer stays with the browser's own run.
    for bytes in [
        (|_: &ListChanges| Some(262_144)) as fn(&ListChanges) -> Option<usize>,
        |_| Some(262_145),
        |_| None,
    ] {
        let changes = tab_changes(
            &plan,
            &Ran::once(&HANDLER, &both),
            &world,
            ([9; 32], 0),
            &mut labels,
            ListDelivery {
                told: Told::Rows,
                bytes,
            },
        );
        assert_eq!(
            changes.is_some_and(|c| c.lists.is_some()),
            bytes(&lists) == Some(262_144)
        );
    }

    // An answer above the limit states no lists, and the page keeps its own run.
    let long = Value::Text("x".repeat(300_000).as_str().into());
    let set = Change::Set(key(REL, 0), KEY, Datum::new(long, public.clone()));
    let much = run(vec![staged(REL, set, &public)]);
    let changes = tab_changes(
        &plan,
        &Ran::once(&HANDLER, &much),
        &world,
        ([9; 32], 0),
        &mut labels,
        delivery(Told::Rows),
    );
    assert!(changes.is_none_or(|changes| changes.lists.is_none()));
}
