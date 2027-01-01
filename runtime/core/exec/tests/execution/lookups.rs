//! A lookup in a handler reads only the rows it returns, however its key is
//! written (LANG-126).
use super::{
    row_labels::{PUBLIC, Tasks},
    *,
};
use commonfabric_core_exec::{Reference, runtime::Run};
use commonfabric_core_ir::identity::Id;

const SOURCE: &str = r#"
import { handler, pattern, type PatternState, type Principal } from "@commonfabric/pattern-language";
interface Person { name: string; status: "open" }
interface Task {
  name: string; number: number; status: "open" | "done";
  owner: Person; by: Principal; parent?: Task; due?: number;
  closed?: string | null; note?: string | null; size?: number | null;
  level: "low" | "high" | null; back: Person | null;
}
interface State { tasks: Task[]; people: Person[]; wanted: string }
const OPEN = "open";
const named = (tasks: Task[], name: string) => tasks.find((t) => t.name === name);
const look = handler<{ key: EVENT }, State>(HANDLER);
export const Work = pattern((s: PatternState<State>) => ({ look: look(s) }));
"#;

/// The task that the lookups below find.
const FOUND: u16 = 6;

fn row_id(id: u16) -> Id {
    let mut bytes = [0; 32];
    bytes[..2].copy_from_slice(&id.to_be_bytes());
    Id::from_bytes(bytes)
}

fn text(prefix: &str, id: u16) -> Value {
    Value::Text(format!("{prefix}{id}").as_str().into())
}

/// One handler over a collection of tasks.
struct Lookup {
    plan: ExecutablePlan,
    lock: commonfabric_core_compiler::PlanLock,
    world: World,
    labels: LabelDictionary,
}

impl Lookup {
    fn new(event: &str, handler: &str, tasks: u16) -> Self {
        let source = SOURCE.replace("EVENT", event).replace("HANDLER", handler);
        let compiled = compile_pattern(&source);
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let labels = LabelDictionary::new();
        let mut world = World::default();
        for (&relation, definition) in &plan.relations {
            world.existence.insert(relation, labels.public());
            for &field in definition.fields.keys() {
                let field = (relation, field);
                world.field_labels.insert(field, labels.public());
            }
        }
        let mut lookup = Self {
            plan,
            lock: compiled.updated_lock,
            world,
            labels,
        };
        for id in 0..tasks {
            let fields = [
                ("name", text("p", id)),
                ("status", Value::Text("open".into())),
            ];
            lookup.insert("people", id, fields);
        }
        for id in 0..tasks {
            let number = Value::Number(Number::new(id.into()));
            let mut fields = vec![
                ("name", text("t", id)),
                ("number", number.clone()),
                // The cases have the order of their names: "done", "open".
                ("status", Value::Enum(u32::from(id == FOUND))),
                ("owner", lookup.reference("people", id / 2)),
                (
                    "by",
                    Value::Principal(if id == FOUND {
                        "alice".into()
                    } else {
                        "bob".into()
                    }),
                ),
            ];
            let null = |yes: bool, value: Value| {
                let (tag, value) = if yes { (0, Value::Null) } else { (1, value) };
                let payload = Datum::new(value, lookup.labels.public());
                Value::Union { tag, payload }
            };
            let other = id != FOUND;
            fields.push(("level", null(other, Value::Enum(0))));
            fields.push(("back", null(other, lookup.reference("people", id / 2))));
            if id > 1 {
                // The task to find has `null` in one field and `-0` in another.
                let size = if other { id.into() } else { -0.0 };
                fields.push(("closed", null(!other, text("c", id))));
                fields.push(("note", null(other, text("t", id))));
                fields.push(("size", null(false, Value::Number(Number::new(size)))));
                fields.push(("parent", lookup.reference("tasks", id / 2)));
                fields.push(("due", number));
            }
            lookup.insert("tasks", id, fields);
        }
        lookup.set_wanted();
        lookup
    }

    /// Gives the state field `wanted` the name of the task to find.
    fn set_wanted(&mut self) {
        let mut fields = self.lock.fields.iter();
        let found = fields.find(|(_, names)| names.active.contains_key("wanted"));
        let (&relation, names) = found.unwrap();
        let (relation, field) = (RelationId(relation), FieldId(names.active["wanted"]));
        let row = RowKey {
            relation,
            id: row_id(0),
        };
        let public = self.labels.public();
        let fields = [(field, Datum::new(text("t", FOUND), public.clone()))].into();
        let existence = public;
        self.world
            .rows
            .insert(row.clone(), Row { existence, fields });
        for (name, &id) in &self.lock.exports.active {
            if name.ends_with(".wanted") {
                self.world.inputs.insert(InputId(id), (row.clone(), field));
            }
        }
    }

    fn relation(&self, name: &str) -> RelationId {
        RelationId(self.lock.relations.active[&format!("entry#Work.{name}")])
    }

    fn reference(&self, name: &str, id: u16) -> Value {
        let relation = self.relation(name);
        let id = row_id(id);
        Value::Reference(Reference::Row(RowKey { relation, id }))
    }

    fn insert(
        &mut self,
        name: &str,
        id: u16,
        fields: impl IntoIterator<Item = (&'static str, Value)>,
    ) {
        let relation = self.relation(name);
        let public = self.labels.public();
        let names = &self.lock.fields[&relation.0].active;
        let fields = fields.into_iter().filter_map(|(name, value)| {
            Some((
                FieldId(*names.get(name)?),
                Datum::new(value, public.clone()),
            ))
        });
        let row = Row {
            existence: public.clone(),
            fields: fields.collect(),
        };
        let key = RowKey {
            relation,
            id: row_id(id),
        };
        self.world
            .row_order
            .insert(key.clone(), (id.into(), public));
        self.world.rows.insert(key, row);
    }

    /// Runs the handler with the fuel an event has.
    fn run(&mut self, key: Value) -> Run {
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        let (handler, args) = arguments(&evaluator, key, &mut self.labels);
        evaluator
            .trace_handler(handler, args, 1, &mut self.labels, 1_000_000)
            .unwrap()
    }

    /// Runs the handler in the reference interpreter, which reads every row.
    fn expected(&mut self, key: Value) -> oracle::Run {
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        let (handler, args) = arguments(&evaluator, key, &mut self.labels);
        let mut world = oracle_world(&self.world);
        let issuer = Value::Principal("alice".into());
        let issuer = oracle_value(&Datum::new(issuer, self.labels.public()));
        world.context.insert(ContextValue::Principal, issuer);
        let environment = Environment {
            delegate: None,
            origin: Default::default(),
            world: &world,
            clearance: alice.clearance(),
            reader: None,
            library: &oracle_library(),
            identity: &identity,
            ingress: 1,
        };
        let args = args.iter().map(oracle_value).collect();
        let labels = &mut self.labels;
        oracle::interpret_handler(&self.plan, handler, args, &environment, labels, 1_000_000)
            .unwrap()
    }
}

/// The plan's handler, with an event that carries `key` and its state inputs.
fn arguments(
    evaluator: &Evaluator<'_>,
    key: Value,
    labels: &mut LabelDictionary,
) -> (HandlerId, Vec<Datum>) {
    let plan = evaluator.plan();
    let (&handler, definition) = plan.handlers.iter().next().unwrap();
    let TypeDef::Row { fields } = &plan.types[definition.argument_row_type.0 as usize] else {
        panic!();
    };
    let field = fields.keys().next().unwrap();
    let event = Value::Record([(field.0, Datum::new(key, labels.public()))].into());
    let mut args = vec![Datum::new(event, labels.public())];
    for id in definition.state.values() {
        args.push(evaluator.input(*id, labels).unwrap());
    }
    (handler, args)
}

/// Every way to write a key that a handler holds, with the event it is sent.
fn spellings() -> Vec<(&'static str, &'static str, &'static str)> {
    let name = "string";
    vec![
        (
            name,
            "(e, s) => { const id = e.key; return s.tasks.filter((t) => t.name === id).length; }",
            "name",
        ),
        (
            name,
            "(e, s) => s.tasks.filter((t) => t.name === e.key).length",
            "name",
        ),
        (
            name,
            "(e, s) => s.tasks.filter((t) => e.key === t.name).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter((t) => t.name === key).length",
            "name",
        ),
        (
            name,
            "({ key }, { tasks }) => tasks.filter((t) => t.name === key).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.find((t) => t.name === key) === undefined ? 0 : 1",
            "name",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.name === s.wanted).length",
            "name",
        ),
        (
            name,
            "(_, { tasks, wanted }) => tasks.filter((t) => t.name === wanted).length",
            "name",
        ),
        (
            "{ name: string }",
            "(e, s) => s.tasks.filter((t) => t.name === e.key.name).length",
            "record",
        ),
        (
            "{ name: string }",
            "({ key: { name } }, s) => s.tasks.filter((t) => t.name === name).length",
            "record",
        ),
        (
            "Task",
            "(e, s) => s.tasks.filter((t) => t.number === e.key.number).length",
            "task",
        ),
        (
            "Task",
            "({ key }, s) => s.tasks.filter((t) => t.name === key.name && t.number === key.number).length",
            "task",
        ),
        (
            "Person",
            "({ key }, s) => s.tasks.filter((t) => t.owner === key).length",
            "person",
        ),
        (
            "Person",
            "(e, s) => s.tasks.filter((t) => t.owner === e.key).length",
            "person",
        ),
        (
            "Task",
            "({ key }, s) => s.tasks.filter((t) => t.owner === key.owner).length",
            "task",
        ),
        (
            name,
            "(_, s, { issuer }) => s.tasks.filter((t) => t.by === issuer).length",
            "name",
        ),
        (
            name,
            "(_, s, context) => s.tasks.filter((t) => t.by === context.issuer).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.some((t) => t.name === key) ? 1 : 0",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter((t) => t.name === key).find((t) => t.number >= 0) === undefined ? 0 : 1",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter(({ name }) => name === key).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter(({ name: n, status }) => n === key && status === \"open\").length",
            "name",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.status === \"open\").length",
            "name",
        ),
        (
            name,
            "({ key }, s) => {
                const found = s.tasks.find((t) => t.name === key);
                if (found === undefined) throw new Error(\"Missing\");
                return s.tasks.filter((t) => t.parent === found).length;
            }",
            "name",
        ),
        (
            name,
            "({ key }, s) => {
                const found = s.tasks.find((t) => t.name === key);
                return found === undefined ? 0 : s.tasks.filter((t) => t.owner === found.owner).length;
            }",
            "name",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.status === (OPEN)).length",
            "name",
        ),
        (
            "Person",
            "({ key }, s) => s.tasks.filter((t) => t.status === key.status).length",
            "person",
        ),
        (name, "({ key }, s) => named(s.tasks, key) === undefined ? 0 : 1", "name"),
        (
            "Task",
            "({ key }, s) => s.tasks.filter((t) => t.due === key.number).length",
            "task",
        ),
        (
            "Task",
            "({ key }, s) => s.tasks.filter((t) => t.parent === key).length",
            "task",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.closed === null).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter((t) => t.closed === null && t.name === key).length",
            "name",
        ),
        (
            name,
            "({ key }, s) => s.tasks.filter((t) => t.note === key).length",
            "name",
        ),
        (
            "string | null",
            "({ key }, s) => s.tasks.filter((t) => t.closed === key).length",
            "null",
        ),
        (
            "Task",
            "({ key }, s) => s.tasks.filter((t) => t.level === key.level).length",
            "task",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.size === 0).length",
            "name",
        ),
        (
            name,
            "(_, s) => s.tasks.filter((t) => t.level === \"high\").length",
            "name",
        ),
        (
            "Person",
            "({ key }, s) => s.tasks.filter((t) => t.back === key).length",
            "person",
        ),
        (
            name,
            "({ key }, s) => {
                let n = 0;
                for (const id of [key]) {
                    if (!s.tasks.some((t) => t.name === id)) continue;
                    n++;
                }
                return n;
            }",
            "name",
        ),
        (
            name,
            "({ key }, s) => {
                let n = 0;
                for (let i = 0; i < 1; i += s.tasks.filter((t) => t.name === key).length) n++;
                return n;
            }",
            "name",
        ),
        (
            name,
            "({ key }, s) => {
                let n = 0;
                while (n < 1) n += s.tasks.filter((t) => t.name === key).length;
                return n;
            }",
            "name",
        ),
        (
            name,
            "({ key }, s) => {
                let n = 0;
                do { if (s.tasks.some((t) => t.name === key)) n++; } while (n < 1);
                return n;
            }",
            "name",
        ),
    ]
}

fn key(lookup: &Lookup, kind: &str) -> Value {
    let name = text("t", FOUND);
    match kind {
        "name" => name,
        "record" => Value::Record([(0, Datum::new(name, lookup.labels.public()))].into()),
        "task" => lookup.reference("tasks", FOUND),
        "person" => lookup.reference("people", FOUND / 2),
        "null" => Value::Union {
            tag: 0,
            payload: Datum::new(Value::Null, lookup.labels.public()),
        },
        _ => panic!("{kind}"),
    }
}

#[test]
fn a_lookup_reads_only_the_rows_it_returns() {
    let mut failed = vec![];
    for (event, handler, kind) in spellings() {
        let runs = [100, 20_000].map(|tasks| {
            let mut lookup = Lookup::new(event, handler, tasks);
            let key = key(&lookup, kind);
            lookup.run(key)
        });
        let found = runs.each_ref().map(|run| match &run.result {
            Ok(result) => match &*result.value {
                Value::Number(found) => f64::from_bits(found.bits()),
                other => panic!("{other:?}"),
            },
            Err(_) => -1.,
        });
        // The people and the tasks refer to rows by half of their number.
        // `named` has one lookup.
        let lookups = handler.matches("tasks.").count().max(1);
        let two = ["t.owner", "t.parent"].iter().any(|n| handler.contains(n));
        let expected = if two { 2. } else { 1. };
        if found != [expected; 2]
            || runs[0].fuel_used != runs[1].fuel_used
            || runs.iter().any(|run| {
                !run.observations.scans.is_empty() || run.observations.ranges.len() != lookups
            })
        {
            let fuel = runs.each_ref().map(|run| run.fuel_used);
            failed.push(format!("{handler}: found {found:?}, fuel {fuel:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_lookup_by_nan_finds_no_row() {
    for field in ["number", "due", "size"] {
        let handler = format!("({{ key }}, s) => s.tasks.filter((t) => t.{field} === key).length");
        let mut lookup = Lookup::new("number", &handler, 8);
        let nan = || Value::Number(Number::new(f64::NAN));
        let payload = Datum::new(nan(), lookup.labels.public());
        let size = Value::Union { tag: 1, payload };
        lookup.insert(
            "tasks",
            8,
            [("number", nan()), ("due", nan()), ("size", size)],
        );
        let expected = lookup.expected(nan()).result.unwrap();
        let expected = matches!(&*expected.value, oracle::Value::Number(n) if n.bits() == 0);
        let found = lookup.run(nan()).result.unwrap();
        let found = matches!(&*found.value, Value::Number(n) if n.bits() == 0);
        assert!(expected && found, "{field}: {expected} {found}");
    }
}

/// No row passes the filter for a group of `NaN`, so reading its first row stops
/// as `throw` does. A group query takes the first of the rows with `NaN`
/// (LANG-153).
#[test]
fn a_group_of_nan_has_a_first_row_only_in_a_group_query() {
    let first = |rows: &str, field: &str| {
        format!(
            "[...new Set({rows}.map((t) => t.{field}))].map((n) => {rows}
                .filter((t) => t.{field} === n).toSorted((a, b) => b.{field} - a.{field})[0])"
        )
    };
    let nan = || Value::Number(Number::new(f64::NAN));

    let handler = format!("({{ key }}, s) => {}.length", first("s.tasks", "number"));
    let mut lookup = Lookup::new("number", &handler, 8);
    assert!(lookup.expected(nan()).result.is_ok());
    assert!(lookup.run(nan()).result.is_ok());
    lookup.insert("tasks", 8, [("number", nan())]);
    let expected = lookup.expected(nan()).result.unwrap_err();
    assert_eq!(expected.fault, oracle::RunFault::Range);
    let found = lookup.run(nan()).result.unwrap_err();
    assert_eq!(found.fault, RunFault::Range);

    let list = format!(
        "{{ list: {}.map((t) => ({{ text: t.text }})) }}",
        first("s.tasks", "rank")
    );
    let mut tasks = Tasks::new(&list);
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, PUBLIC, "b", None);
    let row = tasks.world.rows.values_mut().last().unwrap();
    let rank = row
        .fields
        .values_mut()
        .find(|field| matches!(&*field.value, Value::Number(_)))
        .unwrap();
    rank.value = nan().into();
    assert_eq!(tasks.list().unwrap().rows.len(), 2);
}

#[test]
fn a_lookup_has_the_labels_of_every_row_it_compares() {
    /// One private part of the collection.
    #[derive(Clone, Copy, Debug)]
    enum Private {
        /// The existence of a row.
        Row(u16),
        /// Every field of a row, and the absence of its optional fields.
        Fields(u16),
    }
    let cases = [0, 3, FOUND].map(|id| [Private::Row(id), Private::Fields(id)]);
    for (event, handler, kind) in spellings() {
        for private in cases.as_flattened() {
            let world = |handler: &str| {
                let mut lookup = Lookup::new(event, handler, 8);
                let label = Label {
                    confidentiality: vec![vec![Atom::User("alice".into())]],
                    ..Default::default()
                };
                let secret = lookup.labels.intern(label).unwrap();
                let relation = lookup.relation("tasks");
                let (Private::Row(id) | Private::Fields(id)) = *private;
                let id = row_id(id);
                let row = lookup.world.rows.get_mut(&RowKey { relation, id }).unwrap();
                match private {
                    Private::Row(_) => row.existence = secret.clone(),
                    Private::Fields(_) => {
                        for &field in lookup.plan.relations[&relation].fields.keys() {
                            let absent = Datum::new(Value::Undefined, secret.clone());
                            let value = row.fields.entry(field).or_insert(absent);
                            value.label = secret.clone();
                        }
                    }
                }
                (lookup, secret)
            };
            let (mut lookup, secret) = world(handler);
            let sent = key(&lookup, kind);
            let run = lookup.run(sent.clone());
            let found = run.result.unwrap();
            assert!(!run.observations.ranges.is_empty(), "{handler}");
            assert_eq!(found.label, secret, "{handler} {private:?}");
            let found = oracle_value(&found);
            let expected = lookup.expected(sent).result;
            let expected = expected.unwrap_or_else(|e| panic!("{handler}: {e:?}"));
            assert_eq!(found, expected, "{handler} {private:?}");
            // The same tests over a copy of the rows are no lookups.
            let copied = handler
                .replace("tasks.", "tasks.slice().")
                .replace("named(s.tasks", "named(s.tasks.slice()");
            let (mut copy, secret) = world(&copied);
            let sent = key(&copy, kind);
            let run = copy.run(sent);
            assert!(run.observations.ranges.is_empty(), "{copied}");
            let scanned = run.result.unwrap();
            assert_eq!(found.value, oracle_value(&scanned).value, "{handler}");
            assert_eq!(scanned.label, secret, "{handler} {private:?}");
        }
    }
}

/// Lookups by a field of a person. The type of a person's status has one
/// value, which is a case of a task's status.
const BY_FIELD: [&str; 2] = ["t.name === key.name", "t.status === key.status"];

#[test]
fn a_lookup_has_the_label_of_the_value_it_looks_up() {
    for test in BY_FIELD {
        let handler = format!("({{ key }}, s) => s.tasks.filter((t) => {test}).length");
        let mut lookup = Lookup::new("Person", &handler, 8);
        let key = key(&lookup, "person");
        let public = lookup.labels.public();
        assert_eq!(lookup.run(key.clone()).result.unwrap().label, public);
        let label = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let secret = lookup.labels.intern(label).unwrap();
        let Value::Reference(Reference::Row(person)) = &key else {
            panic!("{key:?}");
        };
        for field in lookup
            .world
            .rows
            .get_mut(person)
            .unwrap()
            .fields
            .values_mut()
        {
            field.label = secret.clone();
        }
        assert_eq!(lookup.run(key).result.unwrap().label, secret, "{test}");
    }
}

/// The key lies in a record of the event. Reading it there makes only the key private,
/// not what the handler does next. In a column that can hold `null`, the key also lies
/// in a union (LABEL-117).
#[test]
fn a_lookup_has_the_label_of_a_key_that_the_event_holds() {
    for column in ["name", "note"] {
        let handler =
            format!("({{ key }}, s) => s.tasks.filter((t) => t.{column} === key.name).length");
        let mut lookup = Lookup::new("{ name: string }", &handler, 8);
        let label = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let secret = lookup.labels.intern(label).unwrap();
        for label in [lookup.labels.public(), secret] {
            for (id, count) in [(FOUND, 1), (99, 0)] {
                let name = Datum::new(text("t", id), label.clone());
                let key = Value::Record([(0, name)].into());
                let run = lookup.run(key.clone());
                assert!(!run.observations.ranges.is_empty(), "{column}");
                let found = run.result.unwrap();
                assert_eq!(*found.value, Value::Number(Number::new(count.into())));
                assert_eq!(found.label, label, "{column}, {count} rows");
                let expected = lookup.expected(key).result.unwrap();
                assert_eq!(oracle_value(&found), expected, "{column}, {count} rows");
            }
        }
    }
}

/// Which rows match is as private as what was pushed into the list that they
/// are compared with. The number of its elements stays public (LABEL-117).
#[test]
fn a_comparison_with_a_list_has_the_labels_of_its_elements() {
    for (body, private) in [
        (
            "return s.tasks.filter((t) => own.includes(t.name)).length;",
            true,
        ),
        (
            "return s.tasks.filter((t) => own.some((name) => name === t.name)).length;",
            true,
        ),
        (
            "return s.tasks.find((t) => own.includes(t.name)) === undefined ? 0 : 1;",
            true,
        ),
        (
            "const first = own[0] ?? ''; return s.tasks.filter((t) => t.name === first).length;",
            true,
        ),
        (
            "return s.tasks.filter((t) => t.number < own.length).length;",
            false,
        ),
    ] {
        let handler =
            format!("({{ key }}, s) => {{ const own: string[] = []; own.push(key.name); {body} }}");
        let mut lookup = Lookup::new("{ name: string }", &handler, 8);
        let label = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let secret = lookup.labels.intern(label).unwrap();
        let name = Datum::new(text("t", FOUND), secret.clone());
        let sent = Value::Record([(0, name)].into());
        let run = lookup.run(sent.clone());
        let result = run.result.unwrap();
        let label = if private {
            secret
        } else {
            lookup.labels.public()
        };
        assert_eq!(*result.value, Value::Number(Number::new(1.)), "{body}");
        assert_eq!(result.label, label, "{body}");
        let expected = lookup.expected(sent).result;
        let expected = expected.unwrap_or_else(|e| panic!("{body}: {e:?}"));
        assert_eq!(oracle_value(&result), expected, "{body}");
    }
}

/// A value that is too deep fails with the label of what is nested in it. The
/// depth of a private list still counts after `pop` has taken it away.
#[test]
fn a_private_list_decides_whether_a_value_is_too_deep() {
    let nested = |inner: &str, levels: u32| {
        let first = format!("const a0 = {inner};");
        (1..=levels).fold(first, |all, i| format!("{all} const a{i} = [a{}];", i - 1))
    };
    // `key.list` is 32 levels deep, and a text in it is one level too deep.
    let bodies = [
        format!(
            "{} const own = [a31]; own.push(a31); return own.length;",
            nested("key.list", 31)
        ),
        format!(
            "const own = [key.list]; const kept = [own]; own.pop();
            {} const all = [a29]; all.push(a29); return all.length;",
            nested("kept", 29)
        ),
        format!(
            "const none: string[] = []; const own = [none, key.list]; own.pop();
            {} const all = [a30]; all.push(a30); return all.length;",
            nested("own", 30)
        ),
    ];
    for (body, private_list) in bodies.into_iter().zip([false, false, true]) {
        let handler = format!("({{ key }}, s) => {{ {body} }}");
        let mut lookup = Lookup::new("{ list: string[] }", &handler, 0);
        let label = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let secret = lookup.labels.intern(label).unwrap();
        for (texts, fits) in [(vec![], true), (vec![text("t", 0)], false)] {
            let list = texts.into_iter();
            let list = list.map(|text| Datum::new(text, secret.clone())).collect();
            let label = if private_list {
                secret.clone()
            } else {
                lookup.labels.public()
            };
            let list = Datum::new(Value::Array(list), label);
            let sent = Value::Record([(0, list)].into());
            let run = lookup.run(sent.clone());
            let expected = lookup.expected(sent);
            assert_eq!(run.fuel_used, expected.fuel_used, "{body}");
            let (run, expected) = (run.result, expected.result);
            if fits {
                let count = run.unwrap();
                assert_eq!(*count.value, Value::Number(Number::new(2.)), "{body}");
                assert_eq!(count.label, lookup.labels.public(), "{body}");
                assert_eq!(oracle_value(&count), expected.unwrap(), "{body}");
            } else {
                let refused = run.unwrap_err();
                assert_eq!(refused.fault, RunFault::ResourceLimit, "{body}");
                assert_eq!(refused.label, secret, "{body}");
                let expected = expected.unwrap_err();
                assert_eq!(expected.fault, oracle::RunFault::ResourceLimit, "{body}");
                assert_eq!(expected.label, secret, "{body}");
            }
        }
    }
}

#[test]
fn a_lookup_reads_its_value_first_and_fails_when_that_row_is_gone() {
    for test in BY_FIELD {
        let handler = format!(
            "({{ key }}, s) => {{
                for (const t of s.tasks) s.tasks.remove(t);
                for (const p of s.people) s.people.remove(p);
                return s.tasks.filter((t) => {test}).length;
            }}"
        );
        let mut lookup = Lookup::new("Person", &handler, 8);
        let key = key(&lookup, "person");
        assert!(lookup.run(key.clone()).result.is_err(), "{test}");
        assert!(lookup.expected(key).result.is_err(), "{test}");
    }
}

/// A reference can outlive its row. A list holds the rows that are there, so such a
/// reference is in no list, whether the handler looks up the row or reads the list.
#[test]
fn a_reference_to_a_missing_row_is_in_no_list() {
    for (test, looked_up) in [
        ("s.tasks.includes(row)", true),
        ("s.tasks.some((t) => t === row)", true),
        ("s.tasks.find((t) => t === row) !== undefined", true),
        ("s.tasks.findLast((t) => t === row) !== undefined", true),
        ("s.tasks.filter((t) => t === row).length === 1", false),
    ] {
        let handler = format!("({{ key: row }}, s) => row !== undefined && {test}");
        let mut lookup = Lookup::new("Task | undefined", &handler, 8);
        let code = format!("{:?}", lookup.plan.functions);
        assert_eq!(code.contains("RowResolve"), looked_up, "{test}");
        for (id, present) in [(FOUND, true), (99, false)] {
            let row = Datum::new(lookup.reference("tasks", id), lookup.labels.public());
            let key = Value::Some(row);
            let found = lookup.run(key.clone()).result.unwrap();
            assert_eq!(*found.value, Value::Bool(present), "{test}, row {id}");
            let expected = lookup.expected(key).result.unwrap();
            assert_eq!(oracle_value(&found), expected, "{test}, row {id}");
        }
    }
}
