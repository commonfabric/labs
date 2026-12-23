//! Exercises rules whose events come from stored rows and derived requests.
use super::*;
use commonfabric_core_exec::{
    issues::{self, Event, Failure, Sent},
    outbox::{DerivedRequestKey, derived::request_digest, native::Request},
    requests::{Asked, Host},
    runtime,
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{IntegrityAtom, TimedLabel};
use std::{cell::RefCell, rc::Rc};

/// A pattern whose only list is evaluated for the user `alice`.
struct Tasks {
    plan: ExecutablePlan,
    lock: commonfabric_core_compiler::PlanLock,
    world: World,
    labels: LabelDictionary,
    identity: SpaceIdentity,
}

impl Tasks {
    fn new(source: &str) -> Self {
        let compiled = compile_pattern(source);
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let labels = LabelDictionary::new();
        let public = labels.public();
        let mut world = World::default();
        for (&relation, definition) in &plan.relations {
            world.existence.insert(relation, public.clone());
            for &field in definition.fields.keys() {
                let field = (relation, field);
                world.field_labels.insert(field, public.clone());
            }
        }
        Self {
            plan,
            lock: compiled.updated_lock,
            world,
            labels,
            identity: SpaceIdentity::new(&[8; 32]),
        }
    }

    fn insert(&mut self, id: u8, label: &TimedLabel, fields: &[(&str, &str)]) {
        let relation = self.lock.relations.active["entry#Work.tasks"];
        let names = &self.lock.fields[&relation].active;
        let row = Row {
            existence: self.labels.public(),
            fields: fields
                .iter()
                .map(|(name, text)| {
                    let value = Value::Text((*text).into());
                    (FieldId(names[*name]), Datum::new(value, label.clone()))
                })
                .collect(),
        };
        let key = RowKey {
            relation: RelationId(relation),
            id: Id::from_bytes([id; 32]),
        };
        self.world.partitions.insert(key.clone(), vec![1]);
        self.world.rows.insert(key, row);
    }

    fn rule(&self, demand: bool) -> RuleId {
        let mut rules = self.plan.rules.iter();
        let is_demand = |rule: &RuleDef| matches!(rule.trigger, RuleTrigger::Demand { .. });
        *rules.find(|(_, r)| is_demand(r) == demand).unwrap().0
    }

    fn events(&mut self) -> Vec<Event> {
        let sent = self.send().unwrap();
        assert_eq!(sent.failed, []);
        sent.events
    }

    fn send(&mut self) -> Result<Sent, Failure> {
        let rule = self.rule(false);
        let alice = session(&self.labels, "alice", 1);
        issues::trigger(
            &verify_plan(&self.plan).unwrap(),
            &mut self.world,
            &alice,
            &self.identity,
            rule,
            &mut self.labels,
        )
    }
}

fn first_text(event: &Event) -> &Value {
    let Value::Record(fields) = &*event.value.value else {
        panic!("expected an event")
    };
    &fields[&0].value
}

#[test]
fn an_event_that_is_undefined_is_held_however_it_is_written() {
    for (event, once) in [
        (
            "{text: string}",
            "once(save, task.done ? {text: task.done} : undefined, task.text)",
        ),
        ("{text: string}", "once(save, event, task.text)"),
        ("string", "once(save, task.done, task.text)"),
    ] {
        let mut tasks = Tasks::new(&format!(
            r#"
import {{handler, once, pattern, type PatternState}} from "@commonfabric/pattern-language";
interface State {{ tasks: {{text: string; done?: string}}[]; count: number }}
const store = handler<{event}, State>((_, s) => {{ s.count += 1; }});
export const Work = pattern((s: PatternState<State>) => {{
  const save = store(s);
  return {{
    save,
    runs: s.tasks.map((task) => {{
      const event = task.done ? {{text: task.done}} : undefined;
      return {once}.pending;
    }}),
  }};
}});
"#
        ));
        let public = tasks.labels.public();
        tasks.insert(1, &public, &[("text", "a")]);
        tasks.insert(2, &public, &[("text", "b"), ("done", "yes")]);
        let events = tasks.events();
        assert_eq!(events.len(), 1, "{once}");
        assert_eq!(events[0].owner, Some(Id::from_bytes([2; 32])), "{once}");
        assert_eq!(*first_text(&events[0]), Value::Text("yes".into()), "{once}");
    }
}

// The event of `once` is a row that the view computes. It holds an optional
// field that has a value as `Some`, and the handler takes the value itself.
#[test]
fn a_handler_takes_a_computed_event_with_an_optional_field() {
    let mut tasks = Tasks::new(
        r#"
import {handler, once, pattern, type PatternState} from "@commonfabric/pattern-language";
interface State { tasks: {text: string; done?: string}[]; last: string }
const store = handler<{text: string; done?: string}, State>(({text, done}, s) => {
  s.last = done ?? text;
});
export const Work = pattern((s: PatternState<State>) => {
  const save = store(s);
  return {
    save,
    runs: s.tasks.map((task) =>
      once(save, {text: task.text, done: task.done}, task.text).pending
    ),
  };
});
"#,
    );
    let public = tasks.labels.public();
    tasks.insert(1, &public, &[("text", "a")]);
    tasks.insert(2, &public, &[("text", "b"), ("done", "yes")]);
    let mut events = tasks.events();
    events.sort_by_key(|event| event.owner);

    let (&handler, definition) = tasks.plan.handlers.iter().next().unwrap();
    let mut fields = tasks.lock.fields.iter();
    let (&relation, names) = fields
        .find(|(_, names)| names.active.contains_key("last"))
        .unwrap();
    let last = FieldId(names.active["last"]);
    let state = RowKey {
        relation: RelationId(relation),
        id: Id::from_bytes([9; 32]),
    };
    let row = Row {
        existence: public.clone(),
        fields: [(last, Datum::new(Value::Text("".into()), public))].into(),
    };
    for input in definition.state.values() {
        tasks.world.inputs.insert(*input, (state.clone(), last));
    }
    let policy = runtime::WritePolicy {
        ceiling: tasks.labels.public(),
        integrity: None,
    };
    let destination = runtime::Destination::Field(state.relation, last);
    tasks.world.destinations.insert(destination, policy);
    tasks.world.partitions.insert(state.clone(), vec![1]);
    tasks.world.rows.insert(state, row);

    let verified = verify_plan(&tasks.plan).unwrap();
    let alice = session(&tasks.labels, "alice", 1);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(
        &verified,
        &tasks.world,
        &alice,
        &tasks.identity,
        &bindings,
        &authority,
    );
    let stored: Vec<_> = events
        .into_iter()
        .map(|event| {
            let mut args = vec![event.value];
            for input in definition.state.values() {
                args.push(evaluator.input(*input, &mut tasks.labels).unwrap());
            }
            let run = evaluator.run_handler(handler, args, 1, &mut tasks.labels, 65_536);
            let [staged] = &run.unwrap().changes[..] else {
                panic!("expected one write")
            };
            let runtime::Change::Set(_, _, value) = &staged.change else {
                panic!("expected an assignment")
            };
            (*value.value).clone()
        })
        .collect();
    assert_eq!(stored, ["a", "yes"].map(|text| Value::Text(text.into())));
}

#[derive(Default)]
struct Requests(RefCell<Vec<Asked>>);

impl Host for Requests {
    fn key(
        &self,
        rule: RuleId,
        request: &Request,
        labels: &LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str> {
        Ok(DerivedRequestKey {
            instance: [0; 32],
            call_site: SiteId([rule.0 as u8; 32]),
            digest: request_digest([0; 32], &[], &request.bytes),
            label_class: (request.label != labels.public()).into(),
            freshness_bucket: 0,
        })
    }

    fn absent(&self, asked: Asked, _: &World, _: &LabelDictionary) -> Result<(), &'static str> {
        self.0.borrow_mut().push(asked);
        Ok(())
    }

    fn unsettled(&self, _: Asked) {}
}

const CLASSIFY: &str = r#"
import {generateText, handler, once, pattern, type PatternState} from "@commonfabric/pattern-language";
interface State { tasks: {text: string}[]; count: number }
const store = handler<{topic: string}, State>((_, s) => { s.count += 1; });
export const Work = pattern((s: PatternState<State>) => {
  const save = store(s);
  return {
    save,
    runs: s.tasks.map((task) => {
      const answer = generateText({prompt: task.text});
      return once(save, answer.result ? {topic: answer.result} : undefined).pending;
    }),
  };
});
"#;

/// Evaluates the rule before and after an answer arrives for each request.
/// Returns the requests and the events, both in the order of their rows.
fn answered(tasks: &mut Tasks) -> (Vec<Asked>, Vec<Event>) {
    let host = Rc::new(Requests::default());
    tasks.world.requests = Some(host.clone());
    assert!(tasks.events().is_empty());
    let asked = host.0.take();
    let relation = RelationId(tasks.rule(true).0);
    for asked in &asked {
        let bytes = Bytes(br#"{"text":"spam"}"#.to_vec());
        let datum = |value| Datum::new(value, asked.label.clone());
        let row = Row {
            existence: asked.label.clone(),
            fields: [
                (FieldId(8), datum(Value::Int(1))),
                (FieldId(10), datum(Value::Bytes(bytes))),
            ]
            .into(),
        };
        let key = RowKey {
            relation,
            id: asked.response,
        };
        tasks.world.partitions.insert(key.clone(), vec![1]);
        tasks.world.rows.insert(key, row);
    }
    let mut events = tasks.events();
    events.sort_by_key(|event| event.owner);
    assert!(host.0.take().is_empty());
    for event in &events {
        assert_eq!(*first_text(event), Value::Text("spam".into()));
    }
    (asked, events)
}

#[test]
fn an_answer_and_its_event_have_the_label_of_their_own_row() {
    let length = CLASSIFY.replace(
        "{prompt: task.text}",
        "{prompt: `${task.text} ${s.tasks.filter((t) => t.text !== \"z\").length}`}",
    );
    for (source, whole) in [(CLASSIFY, false), (&length, true)] {
        for private_row in [false, true] {
            let mut tasks = Tasks::new(source);
            let public = tasks.labels.public();
            let private = Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                ..Default::default()
            };
            let private = tasks.labels.intern(private).unwrap();
            let first = if private_row { &private } else { &public };
            let second = if whole { first } else { &public };
            tasks.insert(1, first, &[("text", "same")]);
            tasks.insert(2, &public, &[("text", "same")]);
            let (asked, events) = answered(&mut tasks);
            let asked_labels: Vec<_> = asked.iter().map(|asked| &asked.label).collect();
            let event_labels: Vec<_> = events.iter().map(|event| &event.value.label).collect();
            assert_eq!(asked_labels, [first, second], "{source}");
            assert_eq!(event_labels, [first, second], "{source}");
            // Equal prompts share one request within a label class.
            assert_eq!(
                asked[0].response == asked[1].response,
                first == second,
                "{source}"
            );
        }
    }
}

/// Runs `evaluate` and returns the requests that it makes.
fn asks(
    tasks: &mut row_labels::Tasks,
    evaluate: impl FnOnce(&mut row_labels::Tasks),
) -> Vec<Asked> {
    let host = Rc::new(Requests::default());
    tasks.world.requests = Some(host.clone());
    evaluate(tasks);
    host.0.take()
}

/// Evaluates the page's list for Alice, or the rule that runs for her.
fn alice_asks(tasks: &mut row_labels::Tasks, by_rule: bool) -> Vec<Asked> {
    asks(tasks, |tasks| {
        if by_rule {
            assert_eq!(row_events::send(tasks).unwrap().failed, []);
        } else {
            tasks.list().unwrap();
        }
    })
}

/// A prompt that reads only a public field.
const RANK: &str = r#"t.rank > 2 ? "late" : "early""#;

/// The second task's text is private to Alice.
#[test]
fn a_page_asks_with_the_label_of_each_row() {
    for (list, prompt, private_rows) in [
        ("s.tasks", "t.text", vec![2]),
        ("s.tasks.filter((t) => t.rank > 1)", "t.text", vec![2]),
        ("s.tasks", RANK, vec![]),
        // The filter reads the private text of a row that it keeps.
        ("s.tasks.filter((t) => t.text !== \"c\")", RANK, vec![2]),
        // A sort compares all rows with each other.
        (
            "s.tasks.toSorted((a, b) => a.rank - b.rank)",
            "t.text",
            vec![2],
        ),
        (
            "s.tasks.toSorted((a, b) => a.text < b.text ? -1 : 1)",
            "t.text",
            vec![1, 2, 3, 4],
        ),
    ] {
        let list = format!(
            "{{ list: {list}.map((t) => ({{ busy: generateText({{ prompt: {prompt} }}).pending }})) }}"
        );
        let mut tasks = row_labels::with_secret(&list, "secret");
        let asked = alice_asks(&mut tasks, false);
        assert!(!asked.is_empty(), "{list}");
        for asked in asked {
            let private = private_rows.iter().map(|id| Some(row_labels::row_id(*id)));
            assert_eq!(
                asked.label != tasks.labels.public(),
                private.into_iter().any(|id| id == asked.owner),
                "{list}"
            );
        }
    }
}

/// On a page, only the value of the row whose prompt throws is unavailable.
#[test]
fn a_prompt_that_throws_leaves_the_other_requests_unchanged() {
    let check = r#"const check = (text: string): string => {
  if (text === "") throw new Error("empty");
  return text;
};"#;
    let list = r#"{ [UI]: <main>{s.tasks.map((t) => {
  const answer = generateText({ prompt: check(t.text) });
  return <p>{answer.pending ? "busy" : answer.result}</p>;
})}</main> }"#;
    let mut tasks = row_labels::Tasks::with_functions(check, list);
    for (id, text) in [(1, "fig"), (2, ""), (3, "plum")] {
        tasks.insert(id, row_labels::PUBLIC, text, None);
    }
    let mut output = None;
    let asked = asks(&mut tasks, |tasks| output = tasks.view().ok());
    let owners: Vec<_> = asked.iter().map(|asked| asked.owner).collect();
    assert_eq!(owners, [1, 3].map(|id| Some(row_labels::row_id(id))));
    let rows = output.unwrap().rows;
    let failed: Vec<_> = rows.iter().map(|row| row.record.reason()).collect();
    let error = commonfabric_core_ir::plan::UnavailableReason::Error;
    assert_eq!(failed, [None, Some(error), None]);
}

const ASK_ON_PAGE: &str =
    "{ list: s.tasks.map((t) => ({ busy: generateText({ prompt: t.text }).pending })) }";

/// The answers of the public rows stay valid for everyone who reads them.
#[test]
fn one_private_row_among_many_public_ones_makes_one_request() {
    let in_rule = "{ send, list: s.tasks.map((t) => {
        const answer = generateText({ prompt: t.text });
        return once(send, answer.result ? { note: answer.result } : undefined).pending;
    }) }";
    for (list, by_rule) in [(ASK_ON_PAGE, false), (in_rule, true)] {
        let mut tasks = row_labels::Tasks::new(list);
        for id in 1..=1000 {
            tasks.insert(id, row_labels::PUBLIC, &format!("review {id}"), None);
        }
        let before = alice_asks(&mut tasks, by_rule);
        tasks.insert(1001, row_labels::private(), "secret", None);
        let mut asked = alice_asks(&mut tasks, by_rule);
        let known: BTreeSet<_> = before.iter().map(|asked| asked.response).collect();
        assert_eq!(known.len(), 1000);
        asked.retain(|asked| !known.contains(&asked.response));
        let owners: BTreeSet<_> = asked.iter().map(|asked| asked.owner).collect();
        assert_eq!(owners, [Some(row_labels::row_id(1001))].into());
        assert_ne!(asked[0].label, tasks.labels.public());
    }
}

/// The schema of the listed rows permits it. The responses need no permission of
/// their own.
#[test]
fn a_list_that_leaves_out_a_withheld_row_asks_for_the_others() {
    let mut tasks = row_labels::with_secret(ASK_ON_PAGE, "secret");
    let bob = Label {
        confidentiality: vec![vec![Atom::User("bob".into())]],
        ..Default::default()
    };
    tasks.insert(5, bob.clone(), "withheld", None);
    let bob = tasks.labels.intern(bob).unwrap();
    let mut rows = tasks.world.rows.iter_mut();
    let (_, row) = rows
        .find(|(key, _)| key.id == row_labels::row_id(5))
        .unwrap();
    row.existence = bob;
    let asked = asks(&mut tasks, |tasks| {
        assert_eq!(tasks.skip().1, [row_labels::row_id(5)]);
    });
    let public = tasks.labels.public();
    let asked: Vec<_> = asked
        .iter()
        .map(|asked| (asked.owner, asked.label == public))
        .collect();
    let own = [(1, true), (2, false), (3, true), (4, true)];
    assert_eq!(
        asked,
        own.map(|(id, public)| (Some(row_labels::row_id(id)), public))
    );
}

/// Bob's task is private to Bob, and Alice's evaluation asks for the others.
#[test]
fn a_row_that_the_writer_may_not_read_leaves_the_other_requests_unchanged() {
    let mut tasks = Tasks::new(CLASSIFY);
    let public = tasks.labels.public();
    let bobs = Label {
        confidentiality: vec![vec![Atom::User("bob".into())]],
        ..Default::default()
    };
    let bobs = tasks.labels.intern(bobs).unwrap();
    for id in 1..=3 {
        let label = if id == 2 { &bobs } else { &public };
        tasks.insert(id, label, &[("text", &format!("text {id}"))]);
    }
    let host = Rc::new(Requests::default());
    tasks.world.requests = Some(host.clone());
    let sent = tasks.send().unwrap();
    assert_eq!(sent.failed, [(Id::from_bytes([2; 32]), Failure::Clearance)]);
    let owners: Vec<_> = host.0.take().iter().map(|asked| asked.owner).collect();
    assert_eq!(owners, [1, 3].map(|id| Some(Id::from_bytes([id; 32]))));
}

#[test]
fn a_row_by_another_author_leaves_the_other_requests_unchanged() {
    let mut tasks = Tasks::new(CLASSIFY);
    let host = Rc::new(Requests::default());
    tasks.world.requests = Some(host.clone());
    let mut responses = BTreeSet::new();
    for (id, author) in [(1, "alice"), (2, "bob"), (3, "carol")] {
        let author = IntegrityAtom::AuthoredBy {
            sender: author.into(),
            message_id: None,
        };
        let label = Label {
            integrity: vec![author],
            ..Default::default()
        };
        let label = tasks.labels.intern(label).unwrap();
        tasks.insert(id, &label, &[("text", &format!("text {id}"))]);
        tasks.events();
        responses.extend(host.0.take().iter().map(|asked| asked.response));
        assert_eq!(responses.len(), id as usize);
    }
}
