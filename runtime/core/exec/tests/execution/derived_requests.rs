//! Exercises rules whose events come from stored rows and derived requests.
use super::*;
use commonfabric_core_exec::{
    issues::{self, Event, Failure, Sent},
    outbox::{DerivedRequestKey, derived::request_digest, native::Request},
    requests::{Asked, Host},
    space_instance::outdated,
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
        self.insert_in("entry#Work.tasks", id, label, fields);
    }

    fn insert_in(&mut self, path: &str, id: u8, label: &TimedLabel, fields: &[(&str, &str)]) {
        let relation = self.lock.relations.active[path];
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
            Default::default(),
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

// The view computes an optional field that has a value as `Some`. The event
// holds the value itself, as an event from a page does.
#[test]
fn a_computed_event_holds_the_value_of_an_optional_field() {
    let mut tasks = Tasks::new(
        r#"
import {handler, once, pattern, type PatternState} from "@commonfabric/pattern-language";
interface State { tasks: {text: string; done?: string}[]; last: string }
const store = handler<{done?: string}, State>(({done}, s) => { s.last = done ?? "none"; });
export const Work = pattern((s: PatternState<State>) => {
  const save = store(s);
  return {
    save,
    runs: s.tasks.map((task) => once(save, {done: task.done}, task.text).pending),
  };
});
"#,
    );
    let public = tasks.labels.public();
    tasks.insert(1, &public, &[("text", "a")]);
    tasks.insert(2, &public, &[("text", "b"), ("done", "yes")]);
    let mut events = tasks.events();
    events.sort_by_key(|event| event.owner);
    let values: Vec<_> = events.iter().map(first_text).collect();
    assert_eq!(values, [&Value::Undefined, &Value::Text("yes".into())]);
}

#[derive(Default)]
struct Requests(RefCell<Vec<Asked>>, Option<[u8; 32]>);

impl Host for Requests {
    fn key(
        &self,
        rule: RuleId,
        request: &Request,
        labels: &mut LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str> {
        Ok(DerivedRequestKey {
            instance: [0; 32],
            call_site: SiteId([rule.0 as u8; 32]),
            digest: request_digest(
                if self.1.is_some() { [1; 32] } else { [0; 32] },
                &request.key,
                &request.bytes,
            ),
            label_class: (request.label != labels.public()).into(),
            freshness_bucket: 0,
        })
    }

    fn previous_sink(&self, _: RuleId) -> Option<[u8; 32]> {
        self.1
    }

    fn absent(
        &self,
        asked: Asked,
        _: &World,
        _: &LabelDictionary,
    ) -> Result<(), std::borrow::Cow<'static, str>> {
        self.0.borrow_mut().push(asked);
        Ok(())
    }

    fn unsettled(&self, _: Asked, _: bool) {}
}

const SEARCH: &str = r#"
import {embed, nearest, pattern, type PatternState} from "@commonfabric/pattern-language";
interface Task { text: string }
interface State { tasks: Task[] }
export const Work = pattern((s: PatternState<State>) => {
  const q = embed({sink: "encoder", text: "needle"});
  const hits = q.result === undefined ? [] :
    nearest(s.tasks, task => embed({sink: "encoder", text: task.text}).result, q.result).slice(0, 1);
  return {hit: hits.map(hit => hit.row.text).join(",")};
});
"#;

fn search_tasks(source: &str) -> (Tasks, Rc<Requests>) {
    use commonfabric_core_exec::{outbox::Recipient, runtime::EmbeddingBinding};
    let mut tasks = Tasks::new(source);
    let requests = Rc::new(Requests::default());
    tasks.world.requests = Some(requests.clone());
    tasks.world.embeddings.insert(
        "encoder".into(),
        EmbeddingBinding {
            model: [7; 32],
            dimension: 2,
            recipient: Recipient::Service,
            response: tasks.labels.public(),
        },
    );
    (tasks, requests)
}

#[test]
fn only_the_searched_list_asks_even_when_another_list_has_the_same_fields() {
    for row in ["Task", "{text: string}"] {
        let source = SEARCH.replace(
            "tasks: Task[]",
            &format!("archive: {row}[]; tasks: {row}[]"),
        );
        let (mut tasks, requests) = search_tasks(&source);
        let public = tasks.labels.public();
        tasks.insert(1, &public, &[("text", "needle")]);
        tasks.insert_in("entry#Work.archive", 2, &public, &[("text", "unrelated")]);
        let verified = verify_plan(&tasks.plan).unwrap();
        let alice = session(&tasks.labels, "alice", 1);
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(
            &verified,
            &tasks.world,
            &alice,
            &tasks.identity,
            &bindings,
            &authority,
        );
        for key in commonfabric_core_exec::requests::row_embeddings(&tasks.plan) {
            key.collect(&eval, &mut tasks.labels);
        }
        let asked = requests.0.borrow();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].embedding.as_ref().unwrap().index_key(), b"needle");
    }
}

#[test]
fn a_search_key_requires_a_request_host_and_observes_the_response_policy() {
    let (mut tasks, requests) = search_tasks(SEARCH);
    let public = tasks.labels.public();
    tasks.insert(1, &public, &[("text", "needle")]);
    let key = tasks.world.rows.keys().next().unwrap().clone();
    let private = tasks
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    tasks.world.embeddings.get_mut("encoder").unwrap().response = private.clone();
    let function = tasks
        .plan
        .functions
        .iter()
        .position(|f| {
            f.body
                .instructions
                .iter()
                .any(|i| matches!(i.operation, Operation::Request { owner: Some(_), .. }))
        })
        .unwrap();
    let verified = verify_plan(&tasks.plan).unwrap();
    let run = |world: &World, name: &str, labels: &mut LabelDictionary| {
        let actor = session(labels, name, 1);
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(
            &verified,
            world,
            &actor,
            &tasks.identity,
            &bindings,
            &authority,
        );
        let argument = Datum::new(
            Value::Reference(commonfabric_core_exec::Reference::Row(key.clone())),
            public.clone(),
        );
        eval.function(FunctionId(function as u32), vec![argument], labels, 100_000)
            .unwrap()
            .result
    };
    let pending = run(&tasks.world, "alice", &mut tasks.labels).unwrap();
    assert_eq!(pending.label, private);
    assert_eq!(requests.0.borrow()[0].label, public);
    assert_eq!(
        run(&tasks.world, "bob", &mut tasks.labels)
            .unwrap_err()
            .fault,
        RunFault::ReadRefused
    );
    assert_eq!(requests.0.borrow().len(), 1);
    tasks.world.requests = None;
    assert_eq!(
        run(&tasks.world, "alice", &mut tasks.labels)
            .unwrap_err()
            .fault,
        RunFault::PolicyUnavailable
    );
}

#[test]
fn a_large_or_refused_key_does_not_starve_later_search_rows() {
    use commonfabric_core_exec::requests::row_embeddings;
    let (mut tasks, requests) = search_tasks(SEARCH);
    let public = tasks.labels.public();
    // Each of the first two keys fits alone. The third exceeds the whole
    // allowance even on its own. None may prevent the last row from asking.
    for (id, len) in [(1, 1400), (2, 1400), (3, 3000), (4, 4)] {
        let text = id.to_string().repeat(len);
        tasks.insert(id, &public, &[("text", &text)]);
    }
    let keys: Vec<_> = row_embeddings(&tasks.plan).collect();
    assert_eq!(keys.len(), 1);
    tasks.plan.rules.get_mut(&keys[0].rule).unwrap().budget.fuel = 2000;
    let verified = verify_plan(&tasks.plan).unwrap();
    let alice = session(&tasks.labels, "alice", 1);
    let (bindings, authority) = Default::default();
    let eval = Evaluator::new(
        &verified,
        &tasks.world,
        &alice,
        &tasks.identity,
        &bindings,
        &authority,
    );
    keys[0].collect(&eval, &mut tasks.labels);
    let asked = requests.0.borrow();
    let texts: Vec<_> = asked
        .iter()
        .map(|a| a.embedding.as_ref().unwrap().index_key())
        .collect();
    assert_eq!(texts.len(), 3);
    assert_eq!(texts[0], vec![b'1'; 1400]);
    assert_eq!(texts[1], vec![b'2'; 1400]);
    assert_eq!(texts[2], b"4444");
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
fn a_named_service_asks_only_for_the_rows_without_an_answer() {
    let keyed = CLASSIFY.replace("{prompt: task.text}", "{prompt: task.text, key: task.text}");
    for source in [CLASSIFY, &keyed] {
        let mut tasks = Tasks::new(source);
        let public = tasks.labels.public();
        tasks.insert(1, &public, &[("text", "answered")]);
        tasks.insert(2, &public, &[("text", "failed")]);
        let (asked, _) = answered(&mut tasks);
        let key = RowKey {
            relation: RelationId(tasks.rule(true).0),
            id: asked[1].response,
        };
        let row = tasks.world.rows.get_mut(&key).unwrap();
        row.fields
            .insert(FieldId(8), Datum::new(Value::Int(2), public.clone()));
        row.fields.insert(
            FieldId(10),
            Datum::new(Value::Bytes(Bytes(b"Unknown".to_vec())), public.clone()),
        );
        tasks.insert(3, &public, &[("text", "new")]);
        let host = Rc::new(Requests(Default::default(), Some([0; 32])));
        tasks.world.requests = Some(host.clone());
        let events = tasks.events();
        assert_eq!(events.len(), 1);
        assert_eq!(*first_text(&events[0]), Value::Text("spam".into()));
        let missing = host.0.take();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].rows[0].id, Id::from_bytes([3; 32]));
    }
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

/// EFFECT-86. The key names the answer, also where the prompts are equal, and
/// its label is part of the request's label.
#[test]
fn a_request_with_another_key_has_an_answer_of_its_own() {
    for (key, texts, shared) in [
        ("task.text", ["1", "2", "1"], true),
        ("{ of: task.text, more: 1 }", ["1", "2", "1"], true),
        ("Number(task.text)", ["1", "2", "1.0"], true),
        ("task", ["1", "1", "1"], false),
    ] {
        let source = CLASSIFY.replace(
            "{prompt: task.text}",
            &format!("{{prompt: \"topic\", key: {key}}}"),
        );
        let mut tasks = Tasks::new(&source);
        let public = tasks.labels.public();
        for (id, text) in (1..).zip(texts) {
            tasks.insert(id, &public, &[("text", text)]);
        }
        let (asked, _) = answered(&mut tasks);
        let [one, two, three] = [0, 1, 2].map(|at| asked[at].response);
        assert_ne!(one, two, "{key}");
        assert_eq!(one == three, shared, "{key}");
    }
    for key in ["task.text", "{ more: 1, of: task.text }"] {
        let source = CLASSIFY.replace(
            "{prompt: task.text}",
            &format!("{{prompt: \"topic\", key: {key}}}"),
        );
        let mut tasks = Tasks::new(&source);
        let private = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let private = tasks.labels.intern(private).unwrap();
        let public = tasks.labels.public();
        tasks.insert(1, &private, &[("text", "same")]);
        tasks.insert(2, &public, &[("text", "same")]);
        let (asked, _) = answered(&mut tasks);
        let labels: Vec<_> = asked.iter().map(|asked| &asked.label).collect();
        assert_eq!(labels, [&private, &public], "{key}");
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

#[test]
fn a_plan_whose_stored_field_has_an_optional_type_is_outdated() {
    let compiled = compile_pattern(
        r#"import {pattern,UI,type PatternState,type Writable} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{x:Writable<number|undefined>}>)=>({[UI]:<p>{s.x.get() ?? 0}</p>}));"#,
    );
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    assert!(!outdated(&plan));
    assert_eq!(wrapped_fields::wrap_fields(&mut plan, false, |_| true), 1);
    verify_plan(&plan).unwrap();
    assert!(outdated(&plan));
}

/// `plan.hex` is what a compiler from before `Operation::Request` made of
/// `main.tsx`. Its page reads the response through an input.
#[test]
fn an_input_for_a_response_has_its_default_and_changes_no_other_read() {
    let digits = include_str!("../fixtures/response-input/plan.hex");
    let digits = digits.split_whitespace().collect::<String>();
    let bytes = (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    let plan = decode_executable(&bytes).unwrap();
    let verified = verify_plan(&plan).unwrap();
    let now = compile_pattern(include_str!("../fixtures/response-input/main.tsx"));
    let now = decode_executable(&now.plan_bytes).unwrap();
    assert!(outdated(&plan) && !outdated(&now));
    let lock = include_str!("../fixtures/response-input/root.lock");
    let lock = commonfabric_core_compiler::PlanLock::parse(lock).unwrap();
    let page = plan.views[&ViewId(lock.views.active["entry#default.[UI]"])].query;
    let state = lock.relations.active["entry#default/PerSpace"];
    let fields = &lock.fields[&state].active;
    let [path, clicks] = ["path", "clicks"].map(|name| FieldId(fields[name]));
    let state = RelationId(state);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let bobs = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("bob".into())]],
            ..Default::default()
        })
        .unwrap();

    let mut read = |bound: bool, label: &TimedLabel| {
        let key = RowKey {
            relation: state,
            id: Id::from_bytes([1; 32]),
        };
        let mut world = World::default();
        world.existence.insert(state, public.clone());
        for &field in plan.relations[&state].fields.keys() {
            world.field_labels.insert((state, field), public.clone());
        }
        let text = Datum::new(Value::Text("/api/example".into()), label.clone());
        world.rows.insert(
            key.clone(),
            Row {
                existence: public.clone(),
                fields: [
                    (path, text),
                    (
                        clicks,
                        Datum::new(Value::Number(Number::new(2.0)), public.clone()),
                    ),
                ]
                .into(),
            },
        );
        if bound {
            for (name, field) in [("path", path), ("clicks", clicks)] {
                let input = lock.exports.active[&format!("input:entry#default.{name}")];
                world.inputs.insert(InputId(input), (key.clone(), field));
            }
        }
        let (bindings, authority) = Default::default();
        let identity = SpaceIdentity::new(&[8; 32]);
        let alice = session(&labels, "alice", 1);
        Evaluator::new(&verified, &world, &alice, &identity, &bindings, &authority)
            .query(page, &[], &mut labels, 100_000, &mut Default::default())
            .map(|output| output.rows[0].record.value.clone())
    };

    let shown = read(true, &public).unwrap();
    let Value::Record(shown) = &*shown else {
        panic!("{shown:?}")
    };
    let shown = shown.values().map(|field| (*field.value).clone());
    assert_eq!(
        shown.collect::<Vec<_>>(),
        [
            Value::Text("/api/example".into()),
            Value::Number(Number::new(2.0)),
            Value::Text("waiting".into()),
            Value::Text("no error".into()),
        ]
    );
    // The value of another input is still required, and its label still counts.
    assert_eq!(read(false, &public).err(), Some(Refusal::InvalidInput));
    assert!(matches!(read(true, &bobs), Err(Refusal::Denied(_))));
}
