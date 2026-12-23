//! A lookup in a handler reads only the rows it returns, however its key is
//! written (LANG-126).
use super::*;
use commonfabric_core_exec::{Reference, runtime::Run};
use commonfabric_core_ir::identity::Id;

const SOURCE: &str = r#"
import { handler, pattern, type PatternState, type Principal } from "@commonfabric/pattern-language";
interface Person { name: string }
interface Task {
  name: string; number: number; status: "open" | "done";
  owner: Person; by: Principal; parent?: Task; due?: number;
}
interface State { tasks: Task[]; people: Person[]; wanted: string }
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
            lookup.insert("people", id, [("name", text("p", id))]);
        }
        for id in 0..tasks {
            let number = Value::Number(Number::new(id.into()));
            let mut fields = vec![
                ("name", text("t", id)),
                ("number", number.clone()),
                ("status", Value::Enum(u32::from(id != FOUND))),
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
            if id > 1 {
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
        let (&handler, definition) = self.plan.handlers.iter().next().unwrap();
        let TypeDef::Row { fields } = &self.plan.types[definition.argument_row_type.0 as usize]
        else {
            panic!();
        };
        let public = self.labels.public();
        let field = fields.keys().next().unwrap();
        let event = Value::Record([(field.0, Datum::new(key, public.clone()))].into());
        let mut args = vec![Datum::new(event, public)];
        for id in definition.state.values() {
            args.push(evaluator.input(*id, &mut self.labels).unwrap());
        }
        evaluator
            .trace_handler(handler, args, 1, &mut self.labels, 1_000_000)
            .unwrap()
    }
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
    ]
}

fn key(lookup: &Lookup, kind: &str) -> Value {
    let name = text("t", FOUND);
    match kind {
        "name" => name,
        "record" => Value::Record([(0, Datum::new(name, lookup.labels.public()))].into()),
        "task" => lookup.reference("tasks", FOUND),
        "person" => lookup.reference("people", FOUND / 2),
        _ => panic!("{kind}"),
    }
}

#[test]
fn a_lookup_reads_only_the_rows_it_returns() {
    let mut failed = vec![];
    for (event, handler, kind) in spellings() {
        let mut fuel = None;
        for tasks in [100, 20_000] {
            let mut lookup = Lookup::new(event, handler, tasks);
            let key = key(&lookup, kind);
            let run = lookup.run(key);
            let found = match &run.result {
                Ok(result) => format!("{:?}", result.value),
                Err(error) => format!("{:?}", error.fault),
            };
            if run.fuel_used != *fuel.get_or_insert(run.fuel_used)
                || !run.observations.scans.is_empty()
                || run.observations.ranges.len() != 1
            {
                failed.push(format!(
                    "{tasks} {handler}: {found}, {} fuel",
                    run.fuel_used
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
