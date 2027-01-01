//! Checks what one row of a list reveals about another (LABEL-118).
use super::*;
use commonfabric_core_exec::{
    Reference,
    availability::{Outcome, Reason},
    eval::{DerivationCounters, QueryOutput},
    runtime::{Limit, RepeatedCalls},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{IntegrityAtom, TimedLabel};
use std::fmt::Write;

pub(super) const PUBLIC: Label = Label {
    confidentiality: vec![],
    integrity: vec![],
};

pub(super) fn row_id(id: u16) -> Id {
    let mut bytes = [0; 32];
    bytes[..2].copy_from_slice(&id.to_be_bytes());
    Id::from_bytes(bytes)
}

/// The first list of a pattern, evaluated for the user `alice`.
pub(super) struct Tasks {
    pub plan: ExecutablePlan,
    lock: commonfabric_core_compiler::PlanLock,
    pub world: World,
    pub labels: LabelDictionary,
}

impl Tasks {
    fn source(functions: &str, list: &str) -> String {
        format!(
            r#"
import {{generateText, handler, isRefused, isUnavailable, once, pattern, principalOf, searchText, type Available, type Default, type PatternState, UI}} from "@commonfabric/pattern-language";
type Kind = {{ type: "plain" }} | {{ type: "marked"; mark: string }};
{functions}
interface Task {{ text: string; rank: number; parent?: Task }}
interface State {{ tasks: Task[]; saved: {{ note: string }}[]; prompt: Default<string, ""> }}
const save = handler<{{ note: string }}, State>(({{ note }}, s) => {{ s.saved.push({{ note }}); }});
export const Work = pattern((s: PatternState<State>) => {{ const send = save(s); return {list}; }});
"#
        )
    }

    /// Compiles `list`, an expression over the state `s` and the verb `send`.
    pub fn new(list: &str) -> Self {
        Self::with_functions("", list)
    }

    /// Compiles `list` with functions that it can call.
    pub fn with_functions(functions: &str, list: &str) -> Self {
        Self::of(&Self::source(functions, list))
    }

    /// Compiles `list` for tasks that also have a `state` of this type.
    pub fn with_state(state: &str, list: &str) -> Self {
        let source = Self::source("", list);
        let field = format!("rank: number; state: {state};");
        Self::of(&source.replace("rank: number;", &field))
    }

    /// Compiles a pattern `Work` with a collection `tasks`.
    pub fn of(source: &str) -> Self {
        Self::with_plan(*compile_pattern(source))
    }

    pub(super) fn with_plan(compiled: commonfabric_core_compiler::CompiledPlan) -> Self {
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
        Self {
            plan,
            lock: compiled.updated_lock,
            world,
            labels,
        }
    }

    pub fn relation(&self) -> RelationId {
        RelationId(self.lock.relations.active["entry#Work.tasks"])
    }

    /// The query of the list. A request in the list has views of its own.
    fn query(&self) -> QueryId {
        let views = self.lock.views.active.iter();
        let lists = views.filter(|(name, _)| name.starts_with("entry#Work."));
        let view = lists.map(|(_, &id)| id).min().unwrap();
        self.plan.views[&ViewId(view)].query
    }

    /// Adds a task whose text has `label`. Its other fields are public.
    pub fn insert(&mut self, id: u16, label: Label, text: &str, parent: Option<u16>) {
        let relation = self.relation();
        let public = self.labels.public();
        let label = self.labels.intern(label).unwrap();
        let names = &self.lock.fields[&relation.0].active;
        let key = |id| RowKey {
            relation,
            id: row_id(id),
        };
        let mut fields = vec![
            ("text", Datum::new(Value::Text(text.into()), label)),
            (
                "rank",
                Datum::new(Value::Number(Number::new(id.into())), public.clone()),
            ),
        ];
        if let Some(parent) = parent {
            let parent = Value::Reference(Reference::Row(key(parent)));
            fields.push(("parent", Datum::new(parent, public.clone())));
        }
        let row = Row {
            existence: public.clone(),
            fields: fields
                .into_iter()
                .map(|(name, value)| (FieldId(names[name]), value))
                .collect(),
        };
        self.world.partitions.insert(key(id), vec![1]);
        self.world.row_order.insert(key(id), (id.into(), public));
        self.world.rows.insert(key(id), row);
    }

    /// Adds a task whose `field` holds a pattern that was not resolved.
    pub(super) fn insert_unresolved(&mut self, id: u16, field: &str) {
        let relation = self.relation();
        let names = &self.lock.fields[&relation.0].active;
        let public = self.labels.public();
        let datum = |value| Datum::new(value, public.clone());
        // The type of a `Writable` field is optional itself.
        let ty = self.plan.relations[&relation].fields[&FieldId(names[field])]
            .ty
            .ty;
        let mut kind = Value::Reason(UnavailableReason::Error);
        if matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. }) {
            kind = Value::Some(datum(kind));
        }
        let fields = [
            ("rank", Value::Number(Number::new(id.into()))),
            (field, kind),
        ];
        let row = Row {
            existence: public.clone(),
            fields: fields
                .into_iter()
                .map(|(name, value)| (FieldId(names[name]), datum(value)))
                .collect(),
        };
        let key = RowKey {
            relation,
            id: row_id(id),
        };
        let order = (id.into(), public.clone());
        self.world.row_order.insert(key.clone(), order);
        self.world.rows.insert(key, row);
    }

    /// Sets the state of the task `id`. Returns whether the plan holds a state by
    /// its place in a set of fixed texts.
    pub fn set_state(&mut self, id: u16, state: &str) -> bool {
        let relation = self.relation();
        let field = FieldId(self.lock.fields[&relation.0].active["state"]);
        let ty = self.plan.relations[&relation].fields[&field].ty.ty;
        let place = match &self.plan.types[ty.0 as usize] {
            TypeDef::Enum { cases } => cases.iter().find(|(_, text)| **text == state.into()),
            _ => None,
        };
        let value = place.map_or_else(
            || Value::Text(state.into()),
            |(&place, _)| Value::Enum(place),
        );
        let is_fixed = place.is_some();
        let value = Datum::new(value, self.labels.public());
        let row = RowKey {
            relation,
            id: row_id(id),
        };
        let row = self.world.rows.get_mut(&row).unwrap();
        row.fields.insert(field, value);
        is_fixed
    }

    /// Makes it private that the task `id` exists.
    pub(super) fn hide(&mut self, id: u16) {
        let label = self.labels.intern(private()).unwrap();
        let mut rows = self.world.rows.keys().cloned();
        let key = rows.find(|key| key.id == row_id(id)).unwrap();
        drop(rows);
        self.world.rows.get_mut(&key).unwrap().existence = label;
    }

    /// Evaluates the list without the tasks that Alice may not read. Returns
    /// it and those tasks.
    pub fn skip(&mut self) -> (QueryOutput, Vec<Id>) {
        self.skip_in(false)
    }

    fn skip_in(&mut self, view: bool) -> (QueryOutput, Vec<Id>) {
        let relation = self.relation();
        let query = self.query();
        self.plan.relations.get_mut(&relation).unwrap().allow_skip = true;
        self.plan.queries.get_mut(&query).unwrap().row_set_mode = RowSetMode::Skip;
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let skipped = std::cell::RefCell::new(vec![]);
        let audit = |row: &RowKey| {
            skipped.borrow_mut().push(row.id);
            Ok(())
        };
        let mut evaluator = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        evaluator.audit = Some(&audit);
        let mut counts = EvalCounters::default();
        let labels = &mut self.labels;
        let output = if view {
            let output = evaluator.available_query(query, &[], labels, 65536, &mut counts);
            output.unwrap()
        } else {
            let output = evaluator.query(query, &[], labels, 65536, &mut counts);
            output.unwrap()
        };
        (output, skipped.into_inner())
    }

    /// Evaluates the list as a paint does. Each function call that is equal to
    /// one in `calls` uses its result. Returns the list, or its limit, and the
    /// fuel that its functions used.
    #[allow(clippy::type_complexity)]
    pub fn paint(
        &mut self,
        calls: Option<&RepeatedCalls>,
        fuel: u64,
    ) -> (Result<Vec<(Id, Datum)>, Option<(Limit, u64)>>, u64) {
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let mut evaluator = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        evaluator.repeated_calls = calls;
        let query = self.query();
        let mut counts = EvalCounters::default();
        let output = evaluator
            .as_view()
            .query(query, &[], &mut self.labels, fuel, &mut counts);
        let rows = output.map(|output| {
            let rows = output.rows.into_iter();
            rows.map(|row| (row.id, row.record)).collect()
        });
        (rows.map_err(|_| counts.limit), counts.function_steps)
    }

    /// Evaluates the list by the shortcuts, by plain interpretation, and by the
    /// reference interpreter, which have to agree.
    pub fn list(&mut self) -> Result<QueryOutput, Refusal> {
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let mut evaluator = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        let query = self.query();
        let mut run = |evaluator: &Evaluator<'_>| {
            let mut counts = EvalCounters::default();
            evaluator.query(query, &[], &mut self.labels, 1_000_000, &mut counts)
        };
        let direct = run(&evaluator);
        let measured = DerivationCounters::default();
        evaluator.derivations = Some(&measured);
        let plain = run(&evaluator);
        let parts = |output: &QueryOutput| {
            let rows = output.rows.iter().map(|row| (row.id, row.record.clone()));
            (output.existence.clone(), rows.collect::<Vec<_>>())
        };
        assert_eq!(direct.as_ref().map(parts), plain.as_ref().map(parts));
        evaluator.derivations = None;
        let calls = RepeatedCalls::default();
        evaluator.repeated_calls = Some(&calls);
        for _ in 0..2 {
            let repeated = run(&evaluator);
            assert_eq!(direct.as_ref().map(parts), repeated.as_ref().map(parts));
        }
        evaluator.repeated_calls = None;
        let expected = oracle_query(&evaluator, query, &[], &mut self.labels).result;
        match (&direct, expected) {
            (Ok(output), Ok(expected)) => {
                let records = output.rows.iter().map(|row| row.record.clone()).collect();
                let list =
                    oracle_value(&Datum::new(Value::Array(records), output.existence.clone()));
                self.assert_covers(&list, &expected);
                let items = |list: &oracle::Datum| match &*list.value {
                    oracle::Value::Array(items) => items.clone(),
                    value => panic!("{value:?}"),
                };
                for (row, expected_row) in items(&list).iter().zip(&items(&expected)) {
                    self.assert_covers(row, expected_row);
                    self.assert_covers(&list, row);
                    self.assert_covers(&expected, expected_row);
                }
                assert_eq!(self.fold(&list), self.fold(&expected));
            }
            (Err(_), Err(_)) => {}
            (direct, expected) => panic!("{:?} {:?}", direct.as_ref().err(), expected.err()),
        }
        direct
    }

    /// Reads the list as a view does, where a failed row fails by itself. In a
    /// pattern with a user interface this is the list that it renders.
    pub(super) fn view(&mut self) -> Outcome<QueryOutput> {
        self.measured_view().0
    }

    /// As `view`, with what the evaluation cost.
    pub(super) fn measured_view(&mut self) -> (Outcome<QueryOutput>, EvalCounters) {
        let mut counts = EvalCounters::default();
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        // The view of a model request has its row as a parameter.
        let mut queries = self.plan.views.values().map(|view| view.query);
        let is_list = |query: &QueryId| self.plan.queries[query].parameters.is_empty();
        let query = queries.rfind(is_list).unwrap();
        let output = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        )
        .available_query(query, &[], &mut self.labels, 1_000_000, &mut counts);
        (output, counts)
    }

    /// Reads the view and reports its fuel use.
    pub(super) fn fuel_view(&mut self) -> (Outcome<QueryOutput>, u64) {
        let (output, counts) = self.measured_view();
        (output, counts.fuel_used)
    }

    /// The value of the first column of a pattern without a list, with the label
    /// of the value alone.
    pub(super) fn first_value(&mut self) -> Datum {
        let verified = verify_plan(&self.plan).unwrap();
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let query = self.query();
        let output = Evaluator::new(
            &verified,
            &self.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        )
        .query(
            query,
            &[],
            &mut self.labels,
            1_000_000,
            &mut EvalCounters::default(),
        );
        first_field(&output.unwrap().rows[0].record)
    }

    /// Checks that `value` has every label that `expected` has.
    fn assert_covers(&mut self, value: &oracle::Datum, expected: &oracle::Datum) {
        let joined = self.labels.join_ids(&value.label, &expected.label);
        assert_eq!(joined.unwrap(), value.label);
    }

    /// Adds the labels inside each value to the label of the value. Where a
    /// function only copies a field, the evaluator also gives the row the
    /// label of the field, and the reference interpreter does not.
    fn fold(&mut self, datum: &oracle::Datum) -> oracle::Datum {
        let mut label = datum.label.clone();
        let mut child = |datum: &oracle::Datum| {
            let datum = self.fold(datum);
            label = self.labels.join_ids(&label, &datum.label).unwrap();
            datum
        };
        let value = match &*datum.value {
            oracle::Value::Array(items) => {
                oracle::Value::Array(items.iter().map(&mut child).collect())
            }
            oracle::Value::Record(fields) => {
                let fields = fields.iter().map(|(id, field)| (*id, child(field)));
                oracle::Value::Record(fields.collect())
            }
            oracle::Value::Some(value) => oracle::Value::Some(child(value)),
            value => value.clone(),
        };
        oracle::Datum::new(value, label)
    }

    /// Lists what a reader of public data learns from the rows. A value that
    /// the reader may not read is shown as `#`.
    fn seen(&mut self) -> Vec<String> {
        let output = self.list().unwrap();
        let public = self.labels.public();
        let mut seen: Vec<_> = output
            .rows
            .iter()
            .filter(|row| row.record.label == public)
            .map(|row| {
                let mut text = String::new();
                show(&row.record, &public, &mut text);
                text
            })
            .collect();
        if output.existence == public {
            seen.push(format!("{} rows", output.rows.len()));
        }
        seen
    }
}

fn show(datum: &Datum, public: &TimedLabel, out: &mut String) {
    if datum.label != *public {
        out.push('#');
        return;
    }
    match &*datum.value {
        Value::Record(fields) => {
            for (id, value) in fields {
                write!(out, "{id}:").unwrap();
                show(value, public, out);
                out.push(' ');
            }
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                show(item, public, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Some(value) => show(value, public, out),
        value => write!(out, "{value:?}").unwrap(),
    }
}

pub(super) fn private() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        ..PUBLIC
    }
}

fn written_by(author: &str) -> Label {
    Label {
        integrity: vec![IntegrityAtom::AuthoredBy {
            sender: author.into(),
            message_id: None,
        }],
        ..PUBLIC
    }
}

fn first_field(datum: &Datum) -> Datum {
    match &*datum.value {
        Value::Record(fields) => fields.values().next().unwrap().clone(),
        _ => panic!("expected a record: {datum:?}"),
    }
}

/// Four tasks. The text of the second is private.
pub(super) fn with_secret(list: &str, secret: &str) -> Tasks {
    let mut tasks = Tasks::new(list);
    tasks.insert(1, PUBLIC, "b", None);
    tasks.insert(2, private(), secret, Some(1));
    tasks.insert(3, PUBLIC, "c", Some(2));
    tasks.insert(4, PUBLIC, "b", Some(1));
    tasks
}

#[test]
fn a_private_row_leaves_the_other_rows_of_a_list_public() {
    for (list, public_rows) in [
        ("{ list: s.tasks.map((t) => ({ v: `${t.text}!` })) }", 3),
        ("{ list: s.tasks.map((t) => t.text) }", 3),
        ("{ list: s.tasks.map((t) => `${t.text}!`) }", 3),
        (
            "{ list: s.tasks.filter((t) => t.text !== \"z\").map((t) => ({ v: t.text })) }",
            3,
        ),
        // The rank decides which rows are here, and it is public.
        (
            "{ list: s.tasks.filter((t) => t.rank > 1).map((t) => ({ v: `${t.text}!` })) }",
            2,
        ),
        (
            "{ list: s.tasks.toSorted((a, b) => b.rank - a.rank).map((t) => ({ v: t.text })) }",
            3,
        ),
        (
            "{ list: s.tasks.map((t) => ({ v: s.tasks.filter((o) => o.rank < t.rank).length })) }",
            4,
        ),
        // The third task reads the private text through its parent.
        (
            "{ list: s.tasks.map((t) => ({ v: t.parent?.text === \"b\" })) }",
            3,
        ),
        // The first and the last task find the first task and read no further.
        (
            "{ list: s.tasks.map((t) => ({ v: s.tasks.some((o) => o.text === t.text) })) }",
            2,
        ),
        (
            "{ list: s.tasks.toSorted((a, b) => a.text < b.text ? -1 : 1).map((t) => ({ v: t.rank })) }",
            0,
        ),
        (
            "{ list: s.tasks.filter((t) => t.text !== \"z\").slice(0, 3).map((t) => ({ v: t.rank })) }",
            0,
        ),
    ] {
        let mut tasks = with_secret(list, "a");
        let public = tasks.labels.public();
        let output = tasks.list().unwrap();
        let rows = output.rows.iter().filter(|r| r.record.label == public);
        assert_eq!(rows.count(), public_rows, "{list}");
        assert_eq!(output.existence == public, public_rows == 4, "{list}");
    }
}

#[test]
fn a_row_that_reads_the_number_of_rows_covers_the_existence_of_each() {
    for (list, public_rows) in [
        ("{ list: s.tasks.map((t) => ({ v: t.rank })) }", 3),
        ("{ list: s.tasks.map((t) => ({ v: s.tasks.length })) }", 0),
        (
            "{ list: s.tasks.toSorted((a, b) => a.rank - b.rank).map((t) => ({ v: t.rank })) }",
            0,
        ),
    ] {
        let mut tasks = with_secret(list, "a");
        tasks.hide(2);
        assert_eq!(tasks.seen().len(), public_rows, "{list}");
    }
}

#[test]
fn a_row_shows_nothing_of_a_private_row_it_does_not_cover() {
    for list in [
        "{ list: s.tasks }",
        "{ list: s.tasks.map((t) => ({ v: `${t.text}!` })) }",
        "{ list: Array.from(s.tasks).map((t, i) => ({ v: t.text, i })) }",
        "{ list: s.tasks.map((t) => ({ v: s.tasks.length })) }",
        "{ list: s.tasks.map((t) => ({ v: s.tasks.some((o) => o.text === \"b\" && o.rank > 1) })) }",
        "{ list: s.tasks.map((t) => ({ v: s.tasks.filter((o) => o.text === t.text).length })) }",
        "{ list: s.tasks.map((t) => ({ v: t.parent?.text === \"b\" })) }",
        "{ list: s.tasks.filter((t) => t.text !== \"b\") }",
        "{ list: s.tasks.filter((t) => t.text !== \"b\").map((t) => ({ v: t.rank })) }",
        "{ list: s.tasks.filter((t) => t.text !== \"b\").map((t) => ({ v: 1 })) }",
        "{ list: s.tasks.map((t) => ({ v: s.tasks.filter((o) => o.text !== \"b\").length + t.rank })) }",
        "{ list: s.tasks.filter((t) => t.text !== \"b\").slice(0, 1).map((t) => ({ v: t.rank })) }",
        "{ list: s.tasks.filter((t) => t.text !== \"b\").slice(-1).map((t) => ({ v: t.rank })) }",
        "{ list: s.tasks.filter((t) => t.parent?.text !== \"b\").map((t) => ({ v: t.rank })) }",
        "{ first: s.tasks.find((t) => t.text !== \"b\") }",
        "{ first: s.tasks.find((t) => t.text !== \"b\")?.rank }",
        "{ first: s.tasks.filter((t) => t.text !== \"b\").find((t) => t.rank > 0) }",
        "{ first: s.tasks.filter((t) => t.text !== \"b\").find((t) => t.rank > 0)?.rank }",
        "{ first: s.tasks.filter((t) => t.text !== \"b\").map((t) => ({ v: t.rank })).find((t) => t.v > 0) }",
        "{ list: s.tasks.toSorted((a, b) => a.text < b.text ? -1 : 1).map((t) => ({ v: t.rank })) }",
        "{ list: s.tasks.toSorted((a, b) => a.text < b.text ? -1 : 1).slice(0, 2) }",
        "{ list: s.tasks.toReversed().map((t) => ({ v: t.text })) }",
        "{ list: [...new Set(s.tasks.map((t) => t.text))] }",
        "{ list: s.tasks.flatMap((t) => t.text === \"b\" ? [t.rank, 0] : [t.rank]) }",
        "{ list: s.tasks.flatMap((t) => s.tasks.filter((o) => o.text === t.text).map((o) => o.rank)) }",
        "{ list: [...s.tasks.filter((t) => t.text === \"b\"), ...s.tasks].map((t) => ({ v: t.rank })) }",
        "{ n: s.tasks.reduce((n, t) => n + (t.text === \"b\" ? 1 : 0), 0) }",
    ] {
        let first = with_secret(list, "a").seen();
        for secret in ["b", "c", "zz", ""] {
            assert_eq!(
                with_secret(list, secret).seen(),
                first,
                "{list} with {secret:?}"
            );
        }
    }
}

/// A view can show a part of its query's rows. Which rows those are depends on
/// the rows before them.
/// The compiler puts a window after a first match. A plan without the window
/// is valid too, and its row depends on the rows that an earlier step rejected.
#[test]
fn a_first_match_covers_the_rows_that_an_earlier_filter_rejected() {
    let list = "{ list: s.tasks.filter((t) => t.text !== \"b\").filter((t) => t.rank > 0) }";
    let mut seen = vec![];
    for secret in ["a", "b"] {
        let mut tasks = with_secret(list, secret);
        let query = tasks.query();
        let nodes = &mut tasks.plan.queries.get_mut(&query).unwrap().nodes;
        let Operator::Project { first, .. } = &mut nodes[2].operator else {
            panic!("{:?}", nodes[2]);
        };
        *first = true;
        seen.push(tasks.seen());
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn a_row_that_a_window_of_a_view_shows_covers_the_whole_list() {
    let mut tasks = with_secret("{ list: s.tasks.filter((t) => t.text !== \"z\") }", "a");
    let count = ConstantId(tasks.plan.constants.len() as u32);
    let ty = plan_type(&mut tasks.plan, TypeDef::Int);
    tasks.plan.constants.push(Constant::Value {
        ty,
        value: Literal::Int { value: 2 },
    });
    let output = tasks.list().unwrap();
    let window = Window {
        order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
            .into_iter()
            .map(|column| OrderKey {
                column,
                direction: Direction::Ascending,
            })
            .collect(),
        anchor: WindowAnchor::Slice,
        direction: Direction::Ascending,
        offset: None,
        count: QueryArgument::Constant { id: count },
    };
    let verified = verify_plan(&tasks.plan).unwrap();
    let alice = session(&tasks.labels, "alice", 1);
    let identity = SpaceIdentity::new(&[8; 32]);
    let (bindings, authority) = Default::default();
    let world = &tasks.world;
    let evaluator = Evaluator::new(&verified, world, &alice, &identity, &bindings, &authority);
    let query = tasks.query();
    let (labels, counts) = (&mut tasks.labels, &mut EvalCounters::default());
    let shown = evaluator
        .template_window(query, &window, &[], &output, labels, 1_000_000, counts)
        .unwrap();
    assert_eq!(shown.rows.len(), 2);
    for row in &shown.rows {
        assert_eq!(row.record.label, shown.existence);
        assert_ne!(row.record.label, labels.public());
    }
}

#[test]
fn a_row_keeps_its_own_author_and_gains_no_other() {
    for (list, kept) in [
        ("{ list: s.tasks.map((t) => ({ v: t.text })) }", true),
        (
            "{ list: s.tasks.filter((t) => t.text !== \"z\").map((t) => ({ v: t.text })) }",
            true,
        ),
        ("{ list: s.tasks.map((t) => ({ v: `${t.text}!` })) }", false),
    ] {
        let mut tasks = Tasks::new(list);
        let authors = ["alice", "bob", "carol"];
        for (id, author) in (1..).zip(authors) {
            tasks.insert(id, written_by(author), author, None);
        }
        let output = tasks.list().unwrap();
        assert_eq!(output.rows.len(), 3);
        for (row, author) in output.rows.iter().zip(authors) {
            let expected = if kept { written_by(author) } else { PUBLIC };
            let value = first_field(&first_field(&row.record));
            let label = tasks.labels.resolve(&value.label).unwrap();
            assert_eq!(label.integrity(), expected.integrity, "{list}");
            let row = tasks.labels.resolve(&row.record.label).unwrap();
            assert!(row.integrity().is_empty(), "{list}");
        }
    }
}

#[test]
fn a_fault_in_one_row_refuses_the_list() {
    let list = r#"{ list: s.tasks.map((t) => ({ v: "x".repeat(t.text === "a" ? -1 : 1) })) }"#;
    assert!(with_secret(list, "a").list().is_err());
    assert_eq!(with_secret(list, "z").seen().len(), 3);
}

#[test]
fn a_fault_of_a_view_stays_in_its_row_and_under_the_label_of_the_row() {
    // The private text decides whether the second row fails.
    let list = r#"{ list: s.tasks.map((t) => ({ v: "x".repeat(t.text === "a" ? -1 : 1) })) }"#;
    let mut shown = Vec::new();
    for secret in ["a", "z"] {
        let mut tasks = with_secret(list, secret);
        let public = tasks.labels.public();
        let rows = tasks.view().unwrap().rows;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].record.reason().is_some(), secret == "a");
        assert_ne!(rows[1].record.label, public);
        shown.push([0, 2, 3].map(|i| {
            let record = &rows[i].record;
            assert!(record.reason().is_none() && record.label == public);
            let mut text = String::new();
            show(record, &public, &mut text);
            (rows[i].id, text)
        }));
    }
    assert_eq!(shown[0], shown[1]);
}

fn read_by(user: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(user.into())]],
        ..PUBLIC
    }
}

/// What Alice's page receives for each row of `list`, with the labels. Only Bob
/// may read the text of the second task, which is `text`, or empty.
fn shown_without(list: &str, text: Option<&str>) -> (Vec<(Id, Datum)>, LabelDictionary) {
    let mut tasks = Tasks::new(list);
    tasks.insert(1, PUBLIC, "b", None);
    tasks.insert(2, read_by("bob"), text.unwrap_or_default(), None);
    tasks.insert(3, PUBLIC, "c", None);
    if text.is_none() {
        let relation = tasks.relation();
        let field = FieldId(tasks.lock.fields[&relation.0].active["text"]);
        let label = tasks.labels.intern(read_by("bob")).unwrap();
        tasks.world.field_labels.insert((relation, field), label);
        let id = row_id(2);
        let row = tasks.world.rows.get_mut(&RowKey { relation, id }).unwrap();
        row.fields.remove(&field);
    }
    let output = tasks.view().unwrap();
    let rows = output.rows.into_iter();
    let rows = rows.map(|row| (row.id, row.record)).collect();
    (rows, tasks.labels)
}

/// Writes out a value with the label of each of its parts.
fn labeled(datum: &Datum, labels: &LabelDictionary) -> String {
    let label = labels.resolve(&datum.label).unwrap();
    match &*datum.value {
        Value::Record(fields) => {
            let field = |(id, value): (&u32, &Datum)| format!("{id}: {}", labeled(value, labels));
            let fields: Vec<_> = fields.iter().map(field).collect();
            format!("{fields:?} {label:?}")
        }
        value => format!("{value:?} {label:?}"),
    }
}

/// The fields of the object that each row of the list shows.
fn cells(rows: &[(Id, Datum)], field: usize) -> Vec<Datum> {
    let part = |record: &Datum, field: usize| {
        let Value::Record(fields) = &*record.value else {
            panic!("{record:?}")
        };
        fields.values().nth(field).unwrap().clone()
    };
    let cell = |(_, row): &(Id, Datum)| part(&part(row, 0), field);
    rows.iter().map(cell).collect()
}

fn column(rows: &[(Id, Datum)], field: usize) -> Vec<Value> {
    let cells = cells(rows, field).into_iter();
    cells.map(|cell| (*cell.value).clone()).collect()
}

/// VIEW-79. Alice sees that the second task is there, and its rank.
#[test]
fn a_view_withholds_only_the_field_that_its_reader_may_not_read() {
    let withheld = Value::Reason(UnavailableReason::Refused);
    let number = |n: f64| Value::Number(Number::new(n));
    let list = "{ list: s.tasks.map((t) => ({ a: t.rank, b: t.text, c: t.text + \"!\" })) }";
    let (rows, _) = shown_without(list, Some("secret"));
    assert_eq!(column(&rows, 0), [1.0, 2.0, 3.0].map(number));
    for (field, texts) in [(1, ["b", "c"]), (2, ["b!", "c!"])] {
        let [first, last] = texts.map(|text| Value::Text(text.into()));
        assert_eq!(column(&rows, field), [first, withheld.clone(), last]);
    }
}

/// VIEW-83. What Alice receives does not depend on the value, on whether there
/// is one, or on whether a computation with it fails.
#[test]
fn a_withheld_field_looks_the_same_for_every_value() {
    for list in [
        "{ list: s.tasks.map((t) => ({ a: t.rank, b: t.text })) }",
        "{ list: s.tasks.map((t) => ({ a: t.rank, b: t.text === \"x\" ? 1 : 2 })) }",
        "{ list: s.tasks.map((t) => ({ a: t.rank, b: \"x\".repeat(t.text === \"x\" ? -1 : 1) })) }",
        "{ list: s.tasks.map((t) => ({ a: isRefused(t.text), b: isUnavailable(t.text) })) }",
    ] {
        let page = |text| {
            let (rows, labels) = shown_without(list, text);
            let row = |(id, record): &(Id, Datum)| (*id, labeled(record, &labels));
            rows.iter().map(row).collect::<Vec<_>>()
        };
        for text in [Some("x"), Some("")] {
            assert_eq!(page(text), page(Some("secret")), "{list}: {text:?}");
        }
        // Here the declared label withholds the whole column.
        assert_eq!(page(None)[1], page(Some("secret"))[1], "{list}");
    }
}

/// VIEW-82. A filter that needs the withheld text withholds the row. A strict
/// list is then withheld as a whole, and `skip` leaves out the row alone.
#[test]
fn a_filter_that_needs_a_withheld_field_withholds_its_row() {
    let list = r#"{ list: s.tasks.filter((t) => t.text !== "c").map((t) => ({ v: t.rank })) }"#;
    let insert = |tasks: &mut Tasks| {
        tasks.insert(1, PUBLIC, "b", None);
        tasks.insert(2, read_by("bob"), "secret", None);
        tasks.insert(3, PUBLIC, "c", None);
    };
    let mut tasks = Tasks::new(list);
    insert(&mut tasks);
    let unavailable = tasks.view().err().unwrap();
    assert_eq!(unavailable.reason, Reason::Refused);

    let mut tasks = Tasks::new(list);
    insert(&mut tasks);
    let (output, skipped) = tasks.skip_in(true);
    let shown: Vec<_> = output.rows.iter().map(|row| row.id).collect();
    assert_eq!(shown, [row_id(1)]);
    assert_eq!(skipped, [row_id(2)]);
}

/// A `skip` leaves out no row for a field that its reader may not read.
#[test]
fn a_list_that_skips_keeps_a_row_with_a_withheld_field() {
    let mut tasks = Tasks::new("{ list: s.tasks.map((t) => ({ v: t.text })) }");
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, read_by("bob"), "secret", None);
    let (output, skipped) = tasks.skip_in(true);
    let rows: Vec<_> = output.rows.into_iter().map(|r| (r.id, r.record)).collect();
    let withheld = Value::Reason(UnavailableReason::Refused);
    assert_eq!(column(&rows, 0), [Value::Text("a".into()), withheld]);
    assert_eq!(skipped, []);
}

/// Only Alice may read the answer that she may not read the text.
#[test]
fn a_view_can_ask_whether_a_field_is_withheld() {
    let list = "{ list: s.tasks.map((t) => ({ a: isRefused(t.text) })) }";
    let (rows, _) = shown_without(list, Some("secret"));
    let answers = [false, true, false].map(Value::Bool);
    assert_eq!(column(&rows, 0), answers);
    let public = |cell: &Datum| cell.label == rows[0].1.label;
    let cells: Vec<_> = cells(&rows, 0).iter().map(public).collect();
    assert_eq!(cells, [true, false, true]);
}

#[test]
fn a_view_that_a_row_ends_covers_the_rows_before_it() {
    // The last row fails for a public reason, after the private text was read.
    let list = r#"{ list: s.tasks.filter((t) => t.text !== "z" && "x".repeat(t.rank === 4 ? -1 : 1) === "x").map((t) => ({ v: t.rank })) }"#;
    let mut tasks = with_secret(list, "a");
    let public = tasks.labels.public();
    let Err(unavailable) = tasks.view() else {
        panic!("a failed filter has no result")
    };
    assert_ne!(unavailable.label, public);
}

#[test]
fn a_fault_has_the_label_of_every_row_read() {
    for list in [
        "{ list: s.tasks.filter((t) => t.text !== \"z\").map((t) => ({ v: t.rank })) }",
        "{ list: s.tasks.map((t) => ({ v: `${t.text}!` })) }",
    ] {
        let mut tasks = with_secret(list, "a");
        let query = tasks.query();
        let function = query_reader(&mut tasks.plan, query);
        let verified = verify_plan(&tasks.plan).unwrap();
        let alice = session(&tasks.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &tasks.world,
            &alice,
            &identity,
            &bindings,
            &authority,
        );
        let world = oracle_world(&tasks.world);
        let library = oracle_library();
        let environment = Environment {
            origin: Default::default(),
            delegate: None,
            world: &world,
            clearance: alice.clearance(),
            reader: None,
            library: &library,
            identity: &identity,
            ingress: 0,
        };
        // With each unit of fuel the evaluation gets further. Once it has read
        // the private text, every fault that follows is private.
        let public = tasks.labels.public();
        let mut private = [false; 2];
        for fuel in 0.. {
            let run = evaluator.function(function, vec![], &mut tasks.labels, fuel);
            let labels = &mut tasks.labels;
            let expected = interpret(&tasks.plan, function, vec![], &environment, labels, fuel);
            let faults = [
                run.unwrap().result.err().map(|error| error.label),
                expected.unwrap().result.err().map(|error| error.label),
            ];
            if faults == [None, None] {
                break;
            }
            for (label, private) in faults.iter().zip(&mut private) {
                let Some(label) = label else { continue };
                assert!(!*private || *label != public, "{list} {fuel}");
                *private |= *label != public;
            }
        }
        assert_eq!(private, [true; 2]);
    }
}

/// The texts of a computed row are parts of an array that the plan fills.
#[test]
fn a_search_over_computed_rows_reads_their_texts() {
    for options in ["", ", weights: [2, 1]"] {
        let functions = format!(
            r#"
function found(text: string, query: string): string {{
  const rows = [{{ name: "blue", note: text }}, {{ name: "red", note: "hat" }}];
  return searchText(rows, query, {{ fields: (r) => [r.name, r.note]{options} }}).map((hit) => hit.row.name).join(" ");
}}"#
        );
        let list = r#"{ list: s.tasks.map((t) => ({ a: found(t.text, "scarf"), b: found(t.text, "hat") })) }"#;
        let mut tasks = Tasks::with_functions(&functions, list);
        tasks.insert(1, private(), "long scarf", None);
        let output = tasks.list().unwrap();
        let found = first_field(&output.rows[0].record);
        let Value::Record(fields) = &*found.value else {
            panic!("{found:?}");
        };
        let own = tasks.labels.intern(private()).unwrap();
        let fields: Vec<_> = fields.values().collect();
        assert_eq!(*fields[0].value, Value::Text("blue".into()));
        assert_eq!(*fields[1].value, Value::Text("red".into()));
        assert!(fields.iter().all(|field| field.label == own));
    }
}

/// What an array still holds does not tell which value was taken out of it. One
/// call gives both, because a result covers the arguments of its call. The
/// length is read before `??` looks at the text, since a condition covers what
/// follows it.
#[test]
fn an_array_loses_the_label_of_an_element_that_is_taken_out() {
    for change in [
        r#"const own = ["a", text]; const taken = own.pop();"#,
        r#"const own = [text, "a"]; const taken = own.shift();"#,
    ] {
        let functions = format!(
            "function both(text: string): {{ left: number; taken: string }} {{
                {change} const left = own.length; return {{ left, taken: taken ?? \"\" }}; }}"
        );
        let list = "{ list: s.tasks.map((t) => ({ v: both(t.text) })) }";
        let mut tasks = Tasks::with_functions(&functions, list);
        tasks.insert(1, private(), "secret", None);
        let output = tasks.list().unwrap();
        let own = tasks.labels.intern(private()).unwrap();
        let both = first_field(&first_field(&output.rows[0].record));
        let Value::Record(fields) = &*both.value else {
            panic!("{both:?}");
        };
        for (text, label) in [(false, tasks.labels.public()), (true, own)] {
            let mut fields = fields.values();
            let field = fields.find(|field| matches!(&*field.value, Value::Text(_)) == text);
            assert_eq!(field.unwrap().label, label, "{change} {both:?}");
        }
    }
}

/// The number of the elements and an element beside a private one say nothing
/// about the private one (LABEL-117). They are private if the private text
/// decided whether, where or under which key the operation took place.
#[test]
fn a_container_depends_on_what_decided_its_shape() {
    let (list, map) = ("own.length", "own.size");
    for (change, count, public) in [
        (r#"const own = ["a"]; own.push(text);"#, list, true),
        (
            r#"const own = ["a"]; own.push(text, text);"#,
            r#"(own[0] ?? "").length"#,
            true,
        ),
        (r#"const own = ["a"]; own[0] = text;"#, list, true),
        (
            r#"const own = ["a"]; own[1] = text;"#,
            r#"(own[0] ?? "").length"#,
            true,
        ),
        (r#"const own = ["a"]; own.unshift(text);"#, list, true),
        (r#"const own = ["a"]; own.splice(0, 0, text);"#, list, true),
        (r#"const own = ["a", "b"]; own.fill(text);"#, list, true),
        (
            r#"const own = new Map<string, string>(); own.set("a", text);"#,
            map,
            true,
        ),
        (
            r#"const own = new Map<string, string>([["a", text]]);"#,
            map,
            true,
        ),
        (
            r#"const own = ["a"]; if (text === "x") own.push("b");"#,
            list,
            false,
        ),
        (
            r#"const own = ["a"]; own[text.length - 6] = "b";"#,
            list,
            false,
        ),
        (
            r#"const own = ["a"]; own.splice(0, text.length - 5);"#,
            list,
            false,
        ),
        (
            r#"const own = ["a"]; own.push(text);"#,
            r#"own.join("").length"#,
            false,
        ),
        (
            r#"const own = ["a"]; own.push(text);"#,
            "JSON.stringify(own).length",
            false,
        ),
        (
            r#"const own = ["a"]; const held = { own }; own.push(text);"#,
            "held.own.length",
            true,
        ),
        (
            r#"const own = ["a"]; const held = { own }; own.push(text);"#,
            "JSON.stringify(held).length",
            false,
        ),
        (
            r#"const own = new Set<string>(); own.add(text);"#,
            map,
            false,
        ),
        (
            r#"const own = new Map<string, string>(); own.set(text, "a");"#,
            map,
            false,
        ),
    ] {
        let functions = format!(
            "function both(text: string): {{ left: number; taken: string }} {{
                {change} const left = {count}; return {{ left, taken: text }}; }}"
        );
        let mut tasks = Tasks::with_functions(
            &functions,
            "{ list: s.tasks.map((t) => ({ v: both(t.text) })) }",
        );
        tasks.insert(1, private(), "secret", None);
        let output = tasks.list().unwrap();
        let own = tasks.labels.intern(private()).unwrap();
        let both = first_field(&first_field(&output.rows[0].record));
        let Value::Record(fields) = &*both.value else {
            panic!("{both:?}");
        };
        let mut fields = fields.values();
        let left = fields.find(|field| matches!(&*field.value, Value::Number(_)));
        let label = if public { tasks.labels.public() } else { own };
        assert_eq!(left.unwrap().label, label, "{change} {count}");
    }
}

#[test]
fn an_element_keeps_its_author_when_an_array_changes() {
    for (body, kept) in [
        (
            r#"const own = ["", ""]; own[1] = text; return own[1] ?? "";"#,
            true,
        ),
        (
            r#"const own = ["", ""]; own[1] = text; return own[0] ?? "";"#,
            false,
        ),
        (
            r#"const own: string[] = []; own.push(text); return own.pop() ?? "";"#,
            true,
        ),
        (
            r#"const own = [text, "b"]; return own.shift() ?? "";"#,
            true,
        ),
        (
            r#"const own = ["b"]; own.splice(0, 1, text); return own[0] ?? "";"#,
            true,
        ),
        (
            r#"const own = [text, "b"]; const first = own[0] ?? "";
               own[0] = own[1] ?? ""; own[1] = first; return own[1] ?? "";"#,
            true,
        ),
        (
            r#"const own = [text, "b"]; const first = own[0] ?? "";
               own[0] = own[1] ?? ""; own[1] = first; return own[0] ?? "";"#,
            false,
        ),
        (
            r#"const own = ["z", text]; own.sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
               return own[0] ?? "";"#,
            true,
        ),
        (
            r#"const own = ["z", text]; own.sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
               return own[1] ?? "";"#,
            false,
        ),
        (
            r#"const own = [text, "b"]; own.reverse(); return own[1] ?? "";"#,
            true,
        ),
        (
            r#"const own = [text, "b"]; const [, ...rest] = ["a", ...own]; return rest[0] ?? "";"#,
            true,
        ),
    ] {
        let functions = format!("function kept(text: string): string {{ {body} }}");
        let list = "{ list: s.tasks.map((t) => ({ v: kept(t.text) })) }";
        let mut tasks = Tasks::with_functions(&functions, list);
        tasks.insert(1, written_by("alice"), "alice", None);
        let output = tasks.list().unwrap();
        let value = first_field(&first_field(&output.rows[0].record));
        let alice = Value::Text("alice".into());
        assert_eq!(*value.value == alice, kept, "{body}");
        let label = tasks.labels.resolve(&value.label).unwrap();
        let integrity = if kept { written_by("alice") } else { PUBLIC }.integrity;
        assert_eq!(label.integrity(), integrity, "{body}");
    }
}

#[test]
fn a_list_that_skips_withheld_rows_labels_each_shown_row_on_its_own() {
    let mut tasks = Tasks::new("{ list: s.tasks.map((t) => ({ v: t.text })) }");
    let bob = Label {
        confidentiality: vec![vec![Atom::User("bob".into())]],
        ..PUBLIC
    };
    tasks.insert(1, PUBLIC, "a", None);
    tasks.insert(2, private(), "b", None);
    tasks.insert(3, bob, "c", None);
    let (output, skipped) = tasks.skip();
    let own = tasks.labels.intern(private()).unwrap();
    let labels: Vec<_> = output.rows.iter().map(|row| &row.record.label).collect();
    assert_eq!(labels, [&tasks.labels.public(), &own]);
    assert_eq!(output.existence, own);
    assert_eq!(skipped, [row_id(3)]);
}

/// An arm receives only the values that it uses. The result still has the
/// labels of the condition and of every argument of the call, also of one that
/// the chosen arm does not read.
#[test]
fn an_arm_that_takes_fewer_values_loses_no_label() {
    let functions = r#"
function pick(flag: boolean, plain: string, other: string): string {
    return flag ? plain : other;
}
function outer(flag: boolean, other: string): string { return pick(flag, "plain", other); }
"#;
    let mut tasks = Tasks::with_functions(
        functions,
        "{ list: s.tasks.map((t) => ({ v: outer(t.rank > 5, t.text) })) }",
    );
    let outer = tasks.plan.functions.iter().position(|function| {
        let TypeDef::Signature { parameters, .. } =
            &tasks.plan.types[function.signature.0 as usize]
        else {
            return false;
        };
        let types = parameters.iter().map(|ty| &tasks.plan.types[ty.0 as usize]);
        types.eq([&TypeDef::Bool, &TypeDef::String])
    });
    let outer = FunctionId(outer.unwrap() as u32);
    let verified = verify_plan(&tasks.plan).unwrap();
    let alice = session(&tasks.labels, "alice", 1);
    let identity = SpaceIdentity::new(&[8; 32]);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(
        &verified,
        &tasks.world,
        &alice,
        &identity,
        &bindings,
        &authority,
    );
    let public = tasks.labels.public();
    let own = tasks.labels.intern(private()).unwrap();
    let cases = [
        (&public, &public, &public),
        (&own, &public, &own),
        (&public, &own, &own),
    ];
    for (flag, (flag_label, other_label, expected)) in [true, false]
        .into_iter()
        .flat_map(|flag| cases.map(|case| (flag, case)))
    {
        let args = vec![
            Datum::new(Value::Bool(flag), flag_label.clone()),
            Datum::new(Value::Text("b".into()), other_label.clone()),
        ];
        let run = evaluator
            .function(outer, args, &mut tasks.labels, 1_000)
            .unwrap();
        let value = run.result.unwrap();
        let text = if flag { "plain" } else { "b" };
        assert_eq!(*value.value, Value::Text(text.into()));
        assert_eq!(value.label, *expected, "{flag} {text}");
        assert_eq!(run.fuel_label, *expected, "{flag} {text}");
    }
}
