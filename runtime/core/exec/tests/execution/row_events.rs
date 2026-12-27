//! Checks that the event of one row of a list does not depend on another row
//! (VIEW-110).
use super::{
    row_labels::{PUBLIC, Tasks, private, row_id, with_secret},
    *,
};
use commonfabric_core_exec::issues::{Failure, RowSteps, Sent, trigger};
use commonfabric_core_ir::identity::Id;

/// Sends the text of each task.
const EACH: &str = "{ send, list: s.tasks.map((t) => once(send, { note: `${t.text}!` }).pending) }";

/// A task with the text "z" makes this callback fail.
const FAILS: &str = r#"{ send, list: s.tasks.map((t) => once(send, { note: "x".repeat(t.text === "z" ? -1 : 1) }).pending) }"#;

fn only_bob() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User("bob".into())]],
        ..PUBLIC
    }
}

/// The pattern's rule that sends events.
fn sending_rule(tasks: &Tasks) -> RuleId {
    let mut rules = tasks.plan.rules.iter();
    let sends = |rule: &RuleDef| !matches!(rule.trigger, RuleTrigger::Demand { .. });
    *rules.find(|(_, rule)| sends(rule)).unwrap().0
}

/// Evaluates the pattern's rule that sends events, as `alice`.
pub(super) fn send(tasks: &mut Tasks) -> Result<Sent, Failure> {
    let verified = verify_plan(&tasks.plan).unwrap();
    let alice = session(&tasks.labels, "alice", 1);
    let identity = SpaceIdentity::new(&[8; 32]);
    let rule = sending_rule(tasks);
    let world = &mut tasks.world;
    trigger(&verified, world, &alice, &identity, rule, &mut tasks.labels)
}

/// The row and the text of each public event, and the number of the others.
fn public_events(tasks: &mut Tasks, sent: &Sent) -> (Vec<(u8, String)>, usize) {
    let public = tasks.labels.public();
    let (shown, hidden): (Vec<_>, Vec<_>) =
        (sent.events.iter()).partition(|event| event.value.label == public);
    let mut shown: Vec<_> = shown
        .into_iter()
        .map(|event| {
            let Value::Record(fields) = &*event.value.value else {
                panic!("an event is a record");
            };
            let Value::Text(note) = &*fields.values().next().unwrap().value else {
                panic!("a note is a text");
            };
            let owner = event.owner.unwrap();
            (
                owner.as_bytes()[1],
                String::from_utf16(&note.to_utf16()).unwrap(),
            )
        })
        .collect();
    shown.sort();
    (shown, hidden.len())
}

fn failures(sent: &Sent) -> Vec<(u8, Failure)> {
    let failed = sent.failed.iter();
    failed.map(|(row, why)| (row.as_bytes()[1], *why)).collect()
}

#[test]
fn a_private_row_leaves_the_events_of_the_other_rows_public() {
    for (list, rows) in [
        (EACH, "b! c! b!"),
        (FAILS, "x x x"),
        (
            r#"{ send, list: s.tasks.filter((t) => t.text !== "c").map((t) => once(send, { note: t.text }).pending) }"#,
            "b b",
        ),
        // A `once` in the filter sends an event for each row that it tests.
        (
            r#"{ send, list: s.tasks.filter((t) => once(send, { note: t.text }).pending === true).map((t) => t.rank) }"#,
            "b c b",
        ),
        // The call is inside a loop over the row's own values.
        (
            r#"{ send, list: s.tasks.map((t) => ["1", "2"].map((n) => once(send, { note: t.text }, n).pending)) }"#,
            "b b c c b b",
        ),
    ] {
        for secret in ["a", "z", "c"] {
            let mut tasks = with_secret(list, secret);
            let sent = send(&mut tasks).unwrap();
            let (shown, _) = public_events(&mut tasks, &sent);
            let texts: Vec<_> = shown.iter().map(|(_, text)| &text[..]).collect();
            assert_eq!(texts.join(" "), rows, "{list} {secret}");
        }
    }
}

/// Gives `s.prompt` the text "b" with `label` in every query that takes it.
fn set_prompt(tasks: &mut Tasks, label: Label) {
    let label = tasks.labels.intern(label).unwrap();
    for (&query, definition) in &tasks.plan.queries {
        for parameter in &definition.parameters {
            let prompt = Datum::new(Value::Text("b".into()), label.clone());
            let parameters = &mut tasks.world.query_parameters;
            parameters.insert((query, parameter.id), prompt);
        }
    }
}

/// Whether an event is sent depends on its key, so the event is as private as
/// each value in the key, also where the event itself says nothing.
#[test]
fn an_event_has_the_labels_of_the_values_in_its_key() {
    for (key, hidden) in [
        ("t.text", 1),
        ("{ rank: t.rank, text: t.text }", 1),
        // These keys do not read the private text beside them.
        ("{ rank: t.rank }", 0),
        ("{ task: t }", 0),
        // Every row uses the prompt, which is private.
        ("{ text: s.prompt, task: t }", 4),
    ] {
        let list = format!(
            r#"{{ send, list: s.tasks.map((t) => once(send, {{ note: "x" }}, {key}).pending) }}"#
        );
        let mut tasks = with_secret(&list, "a");
        set_prompt(&mut tasks, private());
        let sent = send(&mut tasks).unwrap();
        assert!(sent.failed.is_empty(), "{key}");
        let (shown, private) = public_events(&mut tasks, &sent);
        assert_eq!((shown.len(), private), (4 - hidden, hidden), "{key}");
    }
}

/// A page can pass the answer to one of its parts, which gets it without the
/// label of the row around it. So the answer itself has the labels of the key,
/// also where it comes from a public event with an equal key.
#[test]
fn the_answer_of_once_has_the_labels_of_the_values_in_its_key() {
    for (key, prompt, expected) in [
        ("s.prompt", private(), private()),
        ("{ text: s.prompt }", private(), private()),
        ("{ text: s.prompt }", PUBLIC, PUBLIC),
    ] {
        let list = format!(r#"{{ send, sent: once(send, {{ note: "x" }}, {key}).pending }}"#);
        let mut tasks = Tasks::new(&list);
        set_prompt(&mut tasks, PUBLIC);
        let sent = send(&mut tasks).unwrap();
        let [event] = sent.events.as_slice() else {
            panic!("expected one event: {key}")
        };
        let marker = RowKey {
            relation: RelationId(sending_rule(&tasks).0),
            id: event.marker,
        };
        set_prompt(&mut tasks, prompt);
        let expected = tasks.labels.intern(expected).unwrap();
        for pending in [true, false] {
            if !pending {
                let public = tasks.labels.public();
                let reply = Datum::new(Value::Bool(false), public.clone());
                let reply = Value::Record([(1, reply)].into());
                let row = Row {
                    existence: public.clone(),
                    fields: [(ExecutablePlan::REPLY, Datum::new(reply, public))].into(),
                };
                tasks.world.partitions.insert(marker.clone(), vec![1]);
                tasks.world.rows.insert(marker.clone(), row);
            }
            let answer = tasks.first_value();
            assert_eq!(*answer.value, Value::Bool(pending), "{key}");
            assert_eq!(answer.label, expected, "{key} {pending}");
        }
    }
}

#[test]
fn a_row_the_writer_may_not_read_stops_only_its_own_event() {
    let mut tasks = Tasks::new(EACH);
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, only_bob(), "b", None);
    tasks.insert(3, PUBLIC, "c", None);
    let sent = send(&mut tasks).unwrap();
    let shown = vec![(1, "a!".into()), (3, "c!".into())];
    assert_eq!(public_events(&mut tasks, &sent), (shown, 0));
    assert_eq!(failures(&sent), [(2, Failure::Clearance)]);
}

const OPEN_OR_SENT: &str = r#""open" | "sent""#;

/// The new text comes before the others in the order of the plan.
const LATER: &str = r#""later" | "open" | "sent""#;

/// Two tasks, of which one is open and one is sent, and a call with `key` for
/// each. `state` is the type of that field.
fn keyed(state: &str, key: &str) -> Tasks {
    let list = format!(
        "{{ send, list: s.tasks.map((t) => once(send, {{ note: t.text }}, {key}).pending) }}"
    );
    let mut tasks = Tasks::with_state(state, &list);
    for (row, text) in [(1, "open"), (2, "sent")] {
        tasks.insert(row, PUBLIC, "a", None);
        assert_eq!(tasks.set_state(row, text), state != "string");
    }
    tasks
}

/// The markers of the events that are due, by the row of the call.
fn due(tasks: &mut Tasks) -> BTreeMap<Option<Id>, Id> {
    let events = send(tasks).unwrap().events.into_iter();
    events.map(|event| (event.owner, event.marker)).collect()
}

/// A key can be one of a set of fixed texts, also in a record. An update of the
/// pattern can add a text, and the texts before it keep their keys, so no event
/// is sent a second time.
#[test]
fn a_key_of_a_fixed_text_stays_the_same_when_another_text_is_added() {
    let markers = |state: &str, key: &str| {
        let markers = due(&mut keyed(state, key));
        assert_eq!(markers.len(), 2);
        markers
    };
    for key in ["t.state", "{ of: t, state: t.state }"] {
        let before = markers(OPEN_OR_SENT, key);
        assert_eq!(before, markers(LATER, key), "{key}");
        assert_eq!(before, markers("string", key), "{key}");
        let mut swapped = keyed(OPEN_OR_SENT, key);
        swapped.set_state(1, "sent");
        swapped.set_state(2, "open");
        for (row, marker) in due(&mut swapped) {
            assert_ne!(before[&row], marker, "{key}");
        }
    }
}

/// Stores the marker of the task `row` as a server did that named a fixed text by
/// its place. The task is a part of the key where `in_record` says so.
fn store_by_place(tasks: &mut Tasks, row: u16, place: i64, in_record: bool) {
    use commonfabric_core_ir::identity::{Derivation, IdentityKey};
    let mut rules = tasks.plan.rules.iter();
    let (rule, site) = rules
        .find_map(|(rule, definition)| match definition.principal {
            RulePrincipal::Writer { site, .. } => Some((*rule, site)),
            _ => None,
        })
        .unwrap();
    let space = SpaceIdentity::new(&[8; 32]);
    let derived = |from| mint(&space, &Cause::Derived { site, from });
    let source = derived(Derivation::Join {
        left: Id::from_bytes([0; 32]),
        right: Some(row_id(row)),
    });
    let input = derived(Derivation::SubKey {
        input: source,
        key: IdentityKey::Absent,
    });
    let place = IdentityKey::Integer(place);
    let parts = [IdentityKey::Identifier(row_id(row)), place];
    let key = match in_record {
        true => IdentityKey::Tuple(&parts),
        false => parts.into_iter().next_back().unwrap(),
    };
    let marker = RowKey {
        relation: RelationId(rule.0),
        id: derived(Derivation::SubKey { input, key }),
    };
    let stored = Row {
        existence: tasks.labels.public(),
        fields: Default::default(),
    };
    tasks.world.rows.insert(marker, stored);
}

/// An event that an earlier server sent is not sent again.
#[test]
fn a_marker_that_names_a_fixed_text_by_its_place_still_counts() {
    for (key, in_record) in [("t.state", false), ("{ of: t, state: t.state }", true)] {
        let mut tasks = keyed(OPEN_OR_SENT, key);
        store_by_place(&mut tasks, 1, 0, in_record);
        let rows: Vec<_> = due(&mut tasks).into_keys().collect();
        assert_eq!(rows, [Some(row_id(2))], "{key}");
    }
}

/// The limit of such a marker: it says only the place. After an update of the
/// pattern that moves the texts, it counts for the text that has its place now.
/// This is so only for events that a server sent which named texts by place.
#[test]
fn a_marker_by_place_counts_for_another_text_after_an_update_that_moves_the_texts() {
    let mut tasks = keyed(LATER, "t.state");
    // Both events were sent when the texts were "open" and "sent".
    store_by_place(&mut tasks, 1, 0, false);
    store_by_place(&mut tasks, 2, 1, false);
    // "open" has the place 1 now, and "sent" has 2, so both are sent again.
    assert_eq!(due(&mut tasks).len(), 2);
    // The place 0 is that of "later", whose event is not sent for the first task.
    tasks.set_state(1, "later");
    let rows: Vec<_> = due(&mut tasks).into_keys().collect();
    assert_eq!(rows, [Some(row_id(2))]);
}

#[test]
fn a_fault_in_one_row_stops_only_its_own_event() {
    let mut tasks = with_secret(FAILS, "z");
    let sent = send(&mut tasks).unwrap();
    let (shown, hidden) = public_events(&mut tasks, &sent);
    assert_eq!((shown.len(), hidden), (3, 0));
    assert!(matches!(
        failures(&sent)[..],
        [(2, Failure::Refused(_) | Failure::Bound(..))]
    ));
}

/// A row that fails after its call has sent nothing.
#[test]
fn a_row_that_fails_after_its_call_sends_no_event() {
    let list = r#"{ send, list: s.tasks.map((t) => { const sent = once(send, { note: t.text }).pending; return { sent, more: "x".repeat(t.text === "z" ? -1 : 1) }; }) }"#;
    let mut tasks = with_secret(list, "z");
    let sent = send(&mut tasks).unwrap();
    let owners: Vec<_> = sent.events.iter().map(|event| event.owner).collect();
    assert!(!owners.contains(&Some(row_id(2))));
    assert_eq!((owners.len(), sent.failed.len()), (3, 1));
}

/// A list whose filter needs a result that Alice may not read is computed once
/// more, with that call as pending. This costs no more fuel than a list whose call
/// is pending. A filter that fails for another reason is computed once.
#[test]
fn a_list_that_needs_a_withheld_result_is_computed_once_more() {
    let list = r#"{ send, list: s.tasks.filter((t) => once(send, { note: t.text }).pending === true && "x".repeat(t.text === "z" ? -1 : 1) === "x").map((t) => t.rank) }"#;
    let mut tasks = Tasks::new(list);
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, PUBLIC, "b", None);
    let sent = send(&mut tasks).unwrap();
    let mut calls = sent.events.iter();
    let call = calls.find(|event| event.owner == Some(row_id(1))).unwrap();
    let (output, pending) = tasks.measured_view();
    assert_eq!(output.unwrap().rows.len(), 2);

    let public = tasks.labels.public();
    let finished = Datum::new(Value::Bool(false), public.clone());
    let finished = Value::Record([(1, finished)].into());
    let state = RowKey {
        relation: RelationId(tasks.plan.rules.keys().next().unwrap().0),
        id: call.marker,
    };
    for (label, rows, runs) in [(PUBLIC, 1, 1), (only_bob(), 2, 2)] {
        let label = tasks.labels.intern(label).unwrap();
        let result = Datum::new(finished.clone(), label);
        let row = Row {
            existence: public.clone(),
            fields: [(FieldId(11), result)].into(),
        };
        tasks.world.rows.insert(state.clone(), row);
        let (output, counts) = tasks.measured_view();
        assert_eq!(output.unwrap().rows.len(), rows);
        assert_eq!(counts.query_evaluations, runs * pending.query_evaluations);
        if rows == 2 {
            assert_eq!(counts.fuel_used, pending.fuel_used);
        }
    }
    tasks.world.rows.remove(&state);
    tasks.insert(3, PUBLIC, "z", None);
    let (output, counts) = tasks.measured_view();
    assert!(output.is_err());
    assert_eq!(counts.query_evaluations, pending.query_evaluations);
}

/// The rows of a list with more than eight rows share the fuel of eight.
#[test]
fn each_row_has_the_fuel_of_the_whole_rule() {
    for (last, fuel) in [(8, 400), (101, 8 * 400 / 101)] {
        let mut tasks = Tasks::new(EACH);
        for id in 1..last {
            tasks.insert(id, PUBLIC, "a", None);
        }
        tasks.insert(last, private(), &"long ".repeat(12_000), None);
        let rule = tasks.plan.rules.values_mut().next().unwrap();
        rule.budget.fuel = 400;
        let sent = send(&mut tasks).unwrap();
        assert_eq!(public_events(&mut tasks, &sent).0.len(), last as usize - 1);
        let bound = Failure::Bound(commonfabric_core_store::schema::outcome::Limit::Fuel, fuel);
        assert_eq!(failures(&sent), [(last as u8, bound)]);
    }
}

/// The label inside an optional event is part of the event's label.
#[test]
fn an_event_has_the_label_of_the_value_inside_an_option() {
    let list = "{ send, list: s.tasks.map((t) => once(send, t.rank > 0 ? { note: t.text } : undefined).pending) }";
    let mut tasks = with_secret(list, "a");
    let sent = send(&mut tasks).unwrap();
    let (shown, hidden) = public_events(&mut tasks, &sent);
    assert_eq!((shown.len(), hidden), (3, 1));
}

/// A row's share of the fuel counts only the rows that its label covers.
#[test]
fn other_labels_do_not_change_what_a_row_may_use() {
    let mut tasks = Tasks::new(EACH);
    for id in 1..=100 {
        tasks.insert(id, PUBLIC, "a", None);
    }
    let long = "a".repeat(8_960);
    tasks.insert(101, PUBLIC, &long, None);
    let budget = &mut tasks.plan.rules.values_mut().next().unwrap().budget;
    budget.fuel = 2400;
    let sent = send(&mut tasks).unwrap();
    let alone = public_events(&mut tasks, &sent).0;
    assert_eq!(alone.len(), 101);
    let hide = |tasks: &mut Tasks, ids: std::ops::RangeInclusive<u16>, label: Label| {
        let label = tasks.labels.intern(label).unwrap();
        for id in ids {
            tasks.insert(id, PUBLIC, "a", None);
            let mut rows = tasks.world.rows.iter_mut();
            let (_, row) = rows.find(|(key, _)| key.id == row_id(id)).unwrap();
            row.existence = label.clone();
        }
    };
    hide(&mut tasks, 102..=151, only_bob());
    hide(&mut tasks, 152..=201, private());
    let sent = send(&mut tasks).unwrap();
    assert_eq!(public_events(&mut tasks, &sent), (alone, 50));
    assert_eq!(sent.failed.len(), 50);
    // A private row counts the public ones as well.
    tasks.insert(202, PUBLIC, &long, None);
    let private = tasks.labels.intern(private()).unwrap();
    let mut rows = tasks.world.rows.iter_mut();
    let (_, row) = rows.find(|(key, _)| key.id == row_id(202)).unwrap();
    row.existence = private;
    let share = 8 * 2400 / (101 + 51);
    let bound = Failure::Bound(commonfabric_core_store::schema::outcome::Limit::Fuel, share);
    assert!(failures(&send(&mut tasks).unwrap()).contains(&(202, bound)));
}

/// All rows together have the fuel of eight, however many labels there are.
#[test]
fn restricted_rows_share_the_fuel_that_the_common_ones_leave() {
    let group = Label {
        confidentiality: vec![vec![Atom::User("alice".into()), Atom::User("bob".into())]],
        ..PUBLIC
    };
    for list in [PUBLIC, group] {
        restricted_rows_come_last(list);
    }
}

/// Runs a list with the label `list`, in which some rows have fewer readers.
fn restricted_rows_come_last(list: Label) {
    let mut tasks = Tasks::new(EACH);
    let list = tasks.labels.intern(list).unwrap();
    for label in tasks.world.existence.values_mut() {
        label.clone_from(&list);
    }
    // Each restricted row has readers of its own and could use the whole fuel.
    for id in 1..=20 {
        tasks.insert(id, PUBLIC, &"long ".repeat(12_000), None);
        let readers = vec![Atom::User("alice".into()), Atom::User(id.to_string())];
        let label = Label {
            confidentiality: vec![readers],
            ..PUBLIC
        };
        let label = tasks.labels.intern(label).unwrap();
        let mut rows = tasks.world.rows.iter_mut();
        let (_, row) = rows.find(|(key, _)| key.id == row_id(id)).unwrap();
        row.existence = label;
    }
    for id in 21..=25 {
        tasks.insert(id, PUBLIC, "a", None);
    }
    let rule = tasks.plan.rules.values_mut().next().unwrap();
    rule.budget.fuel = 400;
    let sent = send(&mut tasks).unwrap();
    assert_eq!(sent.events.len(), 5);
    let spent = failures(&sent)
        .into_iter()
        .map(|(_, failure)| match failure {
            Failure::Bound(commonfabric_core_store::schema::outcome::Limit::Fuel, spent) => spent,
            failure => panic!("{failure:?}"),
        });
    let spent = Vec::from_iter(spent);
    assert_eq!((spent.len(), spent[0]), (20, 400));
    let common: u64 = 5 * 24;
    assert_eq!(spent.iter().sum::<u64>(), 8 * 400 - common);
}

/// Leaving out a row needs a record, and a rule makes none.
#[test]
fn a_withheld_row_fails_also_in_a_list_that_would_leave_it_out() {
    let mut tasks = Tasks::new(EACH);
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, PUBLIC, "b", None);
    let bob = tasks.labels.intern(only_bob()).unwrap();
    let hidden = tasks.world.rows.keys().find(|key| key.id == row_id(2));
    let hidden = hidden.unwrap().clone();
    tasks.world.rows.get_mut(&hidden).unwrap().existence = bob;
    let query = tasks.plan.rules.values().next().unwrap().query;
    for mode in [RowSetMode::Strict, RowSetMode::Skip] {
        let relation = hidden.relation;
        let skip = mode == RowSetMode::Skip;
        tasks.plan.relations.get_mut(&relation).unwrap().allow_skip = skip;
        tasks.plan.queries.get_mut(&query).unwrap().row_set_mode = mode;
        let sent = send(&mut tasks).unwrap();
        assert_eq!(sent.events.len(), 1);
        assert_eq!(failures(&sent), [(2, Failure::Clearance)]);
    }
}

/// Who wrote a value is part of the row's own labels.
#[test]
fn a_callback_can_read_who_wrote_its_row() {
    let list = r#"{ send, list: s.tasks.map((t) => once(send, principalOf(t.text, "authored-by") !== undefined ? { note: t.text } : undefined).pending) }"#;
    let plan = Tasks::new(list).plan;
    assert!(RowSteps::new(&plan, *plan.rules.keys().next().unwrap()).is_some());
}

/// A value that every row uses is read once, under the fuel of the rule.
#[test]
fn rows_can_share_a_single_value() {
    let list = "{ send, list: s.tasks.filter((t) => t.text !== s.prompt).map((t) => once(send, { note: `${s.prompt} ${t.text}` }).pending) }";
    let mut tasks = with_secret(list, "a");
    let query = tasks.plan.rules.values().next().unwrap().query;
    let parameter = tasks.plan.queries[&query].parameters[0].id;
    for (label, rows, hidden) in [(PUBLIC, vec![(3, "b c".into())], 1), (private(), vec![], 2)] {
        set_prompt(&mut tasks, label);
        let sent = send(&mut tasks).unwrap();
        assert_eq!(public_events(&mut tasks, &sent), (rows, hidden));
    }
    // Without the value no row can be evaluated, so the whole rule waits.
    let pending = Datum::new(
        Value::Reason(UnavailableReason::Pending),
        tasks.labels.public(),
    );
    tasks.world.reasons.insert(parameter, pending);
    assert_eq!(send(&mut tasks).err(), Some(Failure::Waiting));
}

/// Two rows can send under one key where the call belongs to a row that both of
/// them refer to.
#[test]
fn a_step_that_replaces_the_rows_makes_them_dependent() {
    let list = "{ send, list: s.tasks.filter((t) => t.rank > 0).map((t) => once(send, { note: t.text }).pending) }";
    let mut plan = Tasks::new(list).plan;
    let (&rule, definition) = plan.rules.iter().next().unwrap();
    assert!(RowSteps::new(&plan, rule).is_some());
    let query = plan.queries.get_mut(&definition.query).unwrap();
    let filter = query.nodes.iter_mut().find_map(|node| {
        let (from, function) = match &node.operator {
            Operator::Filter { from, predicate } => (from.clone(), *predicate),
            Operator::Project {
                from,
                function,
                filter: true,
                ..
            } => (from.clone(), *function),
            _ => return None,
        };
        Some((&mut node.operator, from, function))
    });
    let (operator, from, function) = filter.unwrap();
    *operator = Operator::Map {
        from,
        function,
        sub_key: None,
    };
    assert!(RowSteps::new(&plan, rule).is_none());
}

/// A function that the callback calls has no row to give to the call.
#[test]
fn a_call_in_another_function_makes_the_rows_dependent() {
    let mut plan = Tasks::new(EACH).plan;
    let rule = *plan.rules.keys().next().unwrap();
    let issues = |op: &_| matches!(op, Operation::Issue { .. });
    let sender = (plan.functions.iter()).position(|function| function.body.contains_op(issues));
    let sender = sender.unwrap();
    assert!(RowSteps::new(&plan, rule).is_some());
    let mut helper = plan.functions[sender].clone();
    let helper_id = FunctionId(plan.functions.len() as u32);
    plan.functions[sender].calls.insert(helper_id);
    helper
        .body
        .instructions
        .retain(|step| !issues(&step.operation));
    plan.functions.push(helper.clone());
    assert!(RowSteps::new(&plan, rule).is_some());
    helper = plan.functions[sender].clone();
    helper.calls = Default::default();
    *plan.functions.last_mut().unwrap() = helper;
    assert!(RowSteps::new(&plan, rule).is_none());
}

/// Where a step looks at several rows, or a callback reads a list, the events
/// carry the label of the whole list, and one failure stops them all.
#[test]
fn rows_that_depend_on_each_other_are_evaluated_together() {
    for list in [
        "s.tasks.toSorted((a, b) => a.rank - b.rank).slice(0, 9).map((t) => once(send, { note: t.text }).pending)",
        "s.tasks.map((t, i) => once(send, { note: `${i} ${t.text}` }).pending)",
        "s.tasks.map((t) => once(send, { note: `${t.text} ${s.tasks.length}` }).pending)",
        "s.tasks.map((t) => once(send, { note: `${t.text} ${s.tasks.filter((u) => u.text === t.text).length}` }).pending)",
        "s.tasks.flatMap((t) => [once(send, { note: t.text }).pending])",
        "[once(send, { note: s.tasks.map((t) => t.text).join() }).pending]",
    ] {
        let mut tasks = with_secret(&format!("{{ send, list: {list} }}"), "a");
        let sent = send(&mut tasks).unwrap();
        let (shown, hidden) = public_events(&mut tasks, &sent);
        assert_eq!(shown, [], "{list}");
        assert_ne!(hidden, 0, "{list}");
        assert!(sent.failed.is_empty());

        tasks.insert(5, only_bob(), "a", Some(1));
        assert_eq!(send(&mut tasks).err(), Some(Failure::Clearance), "{list}");
    }
}
