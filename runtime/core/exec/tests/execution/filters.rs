//! A view's filter tests the rows that can match, and gives the same rows,
//! labels, fuel and faults as a view that tests every row.
use super::*;
use commonfabric_core_exec::{
    Reference, VerifiedPlan, availability::Outcome, eval::DerivationCounters,
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::TimedLabel;
use std::rc::Rc;

const SOURCE: &str = r#"
import { pattern, type Default, type PatternState, type Principal } from "@commonfabric/pattern-language";
interface Topic { name: string }
interface Item {
  key: string; by: Principal; topic: Topic; status: "open" | "closed";
  done: boolean; n: number; maybe?: string; back?: Topic;
}
interface State {
  items: Default<Item[], []>; topics: Default<Topic[], []>;
  selected: Default<string, "">; chosen?: Topic;
}
export const Board = pattern((s: PatternState<State>, { viewer }) => ({
OUTPUTS
}));
"#;

/// Filters that a page writes, which keep one row in twenty of `items`.
const SELECTIVE: [&str; 22] = [
    "s.items.filter((r) => r.key === s.selected)",
    "s.items.filter((r) => s.selected === r.key)",
    "s.items.filter((r) => r.key === \"k3\")",
    "s.items.filter((r) => r.by === viewer)",
    "s.items.filter((r) => viewer === r.by)",
    "s.items.filter((r) => r.topic === s.chosen)",
    "s.items.filter((r) => s.chosen !== undefined && r.topic === s.chosen)",
    "s.items.filter((r) => r.status === \"open\")",
    "s.items.filter((r) => r.done)",
    "s.items.filter((r) => r.done === true)",
    "s.items.filter((r) => r.key === s.selected && r.n === 3)",
    "s.items.filter((r) => r.key === s.selected && !r.done)",
    "s.items.filter((r) => r.by === viewer || r.done)",
    "s.items.filter((r) => r.by === viewer && r.key === s.selected)",
    "s.items.filter((r) => r.maybe === s.selected)",
    "s.items.filter((r) => r.maybe !== undefined)",
    "s.items.filter((r) => r.back === s.chosen)",
    "s.items.filter((r) => r.key === s.selected).slice(0, 5)",
    "s.items.filter((r) => r.key === s.selected).toSorted((a, b) => b.n - a.n).slice(0, 5)",
    "s.items.filter((r) => r.key === s.selected).length",
    "s.items.find((r) => r.key === s.selected)",
    "s.items.some((r) => r.by === viewer)",
];

/// Filters that keep most of the rows.
const BROAD: [&str; 4] = [
    "s.items.filter((r) => !r.done)",
    "s.items.filter((r) => r.key !== s.selected)",
    "s.items.filter((r) => r.maybe === undefined)",
    "s.items.filter((r) => s.chosen === undefined || r.topic === s.chosen)",
];

fn row_id(id: u32) -> Id {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&id.to_be_bytes());
    Id::from_bytes(bytes)
}

/// A view for each of a list of filters over one collection.
struct Board {
    plan: Rc<ExecutablePlan>,
    lock: commonfabric_core_compiler::PlanLock,
    world: World,
    labels: LabelDictionary,
}

/// What a reader can tell about one evaluation.
#[derive(Debug, PartialEq)]
struct Seen {
    result: Outcome<(TimedLabel, Vec<(Id, Datum)>)>,
    refusal: Option<Refusal>,
    fuel: u64,
    steps: u64,
}

impl Board {
    fn new(filters: &[&str]) -> Self {
        let outputs = filters.iter().enumerate();
        let outputs: Vec<_> = outputs.map(|(i, f)| format!("  f{i}: {f},")).collect();
        let compiled = compile_pattern(&SOURCE.replace("OUTPUTS", &outputs.join("\n")));
        let plan = Rc::new(decode_executable(&compiled.plan_bytes).unwrap());
        let labels = LabelDictionary::new();
        let mut world = World::default();
        for (&relation, definition) in &plan.relations {
            world.existence.insert(relation, labels.public());
            for &field in definition.fields.keys() {
                let field = (relation, field);
                world.field_labels.insert(field, labels.public());
            }
        }
        let mut board = Self {
            plan,
            lock: compiled.updated_lock,
            world,
            labels,
        };
        for id in 0..20 {
            let name = Value::Text(format!("t{id}").as_str().into());
            board.insert("topics", id, [("name", name)]);
        }
        board
    }

    fn relation(&self, name: &str) -> RelationId {
        RelationId(self.lock.relations.active[&format!("entry#Board.{name}")])
    }

    fn topic(&self, id: u32) -> Value {
        let relation = self.relation("topics");
        let id = row_id(id);
        Value::Reference(Reference::Row(RowKey { relation, id }))
    }

    fn insert(
        &mut self,
        name: &str,
        id: u32,
        fields: impl IntoIterator<Item = (&'static str, Value)>,
    ) {
        let relation = self.relation(name);
        let public = self.labels.public();
        let names = &self.lock.fields[&relation.0].active;
        let fields = fields.into_iter().map(|(name, value)| {
            let value = Datum::new(value, public.clone());
            (FieldId(names[name]), value)
        });
        let row = Row {
            existence: public.clone(),
            fields: fields.collect(),
        };
        let id = row_id(id);
        let key = RowKey { relation, id };
        let order = (
            u64::from(u32::from_be_bytes(id.as_bytes()[..4].try_into().unwrap())),
            public,
        );
        self.world.row_order.insert(key.clone(), order);
        self.world.rows.insert(key, row);
    }

    /// Adds an item whose kind decides every field. Kind 3 is the one that the
    /// selective filters keep.
    fn item(&mut self, id: u32, kind: u32) {
        let hit = kind == 3;
        // The texts have every length from none, and more than one byte for
        // some of their characters.
        let key = match kind {
            0 => String::new(),
            3 => "k3".into(),
            _ => "ké".repeat(kind as usize),
        };
        let by = if hit {
            "alice".into()
        } else {
            "b".repeat(kind as usize)
        };
        let mut fields = vec![
            ("key", Value::Text(key.as_str().into())),
            ("by", Value::Principal(by.as_str().into())),
            ("topic", self.topic(kind)),
            ("status", Value::Enum(u32::from(hit))),
            ("done", Value::Bool(hit)),
            ("n", Value::Number(Number::new(f64::from(kind)))),
        ];
        if hit {
            fields.push(("maybe", Value::Text("k3".into())));
        }
        if kind < 4 {
            fields.push(("back", self.topic(kind)));
        }
        self.insert("items", id, fields);
    }

    /// Sets the state fields that the filters compare with.
    fn choose(&mut self, selected: &str, chosen: Option<u32>) {
        let chosen = chosen.map(|id| self.topic(id));
        let values = [
            ("selected", Some(Value::Text(selected.into()))),
            ("chosen", chosen),
        ];
        for (name, value) in values {
            let mut fields = self.lock.fields.iter();
            let found = fields.find(|(_, names)| names.active.contains_key(name));
            let (&relation, names) = found.unwrap();
            let (relation, field) = (RelationId(relation), FieldId(names.active[name]));
            let id = row_id(0);
            let key = RowKey { relation, id };
            let public = self.labels.public();
            let mut row = self.world.rows.remove(&key).unwrap_or(Row {
                existence: public.clone(),
                fields: Default::default(),
            });
            row.fields.remove(&field);
            if let Some(value) = value {
                row.fields.insert(field, Datum::new(value, public));
            }
            self.world.rows.insert(key.clone(), row);
            for (export, &id) in &self.lock.exports.active {
                if export.ends_with(&format!(".{name}")) {
                    let input = (key.clone(), field);
                    self.world.inputs.insert(InputId(id), input);
                }
            }
        }
    }

    /// The query of the output with this number.
    fn query(&self, output: usize) -> QueryId {
        let view = self.lock.views.active[&format!("entry#Board.f{output}")];
        self.plan.views[&ViewId(view)].query
    }

    /// Evaluates one output for Alice, and again testing every row.
    fn compare(
        &mut self,
        verified: &VerifiedPlan<'_>,
        output: usize,
        budget: u64,
    ) -> (Seen, EvalCounters) {
        let alice = session(&self.labels, "alice", 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let query = self.query(output);
        let world = &self.world;
        let mut evaluator =
            Evaluator::new(verified, world, &alice, &identity, &bindings, &authority);
        let measured = DerivationCounters::default();
        // Measuring each call makes the evaluator test every row.
        let [full, short] = [Some(&measured), None].map(|derivations| {
            evaluator.derivations = derivations;
            let mut counts = EvalCounters::default();
            let labels = &mut self.labels;
            let result = evaluator.available_query(query, &[], labels, budget, &mut counts);
            let result = result.map(|output| {
                let rows = output.rows.into_iter().map(|row| (row.id, row.record));
                (output.existence, rows.collect())
            });
            let refusal = result.is_err().then(|| {
                let mut counts = EvalCounters::default();
                let result = evaluator.query(query, &[], labels, budget, &mut counts);
                result.err().expect("the same read fails again")
            });
            let seen = Seen {
                result,
                refusal,
                fuel: counts.fuel_used,
                steps: counts.function_steps,
            };
            (seen, counts)
        });
        let cost = |seen: &Seen| (seen.fuel, seen.steps);
        assert_eq!(
            cost(&short.0),
            cost(&full.0),
            "output {output}, budget {budget}"
        );
        assert_eq!(short.0, full.0, "output {output}, budget {budget}");
        short
    }
}

const BUDGET: u64 = 10_000_000;

#[test]
fn a_filter_tests_only_the_rows_that_can_match() {
    let mut board = Board::new(&SELECTIVE);
    let plan = board.plan.clone();
    let verified = verify_plan(&plan).unwrap();
    for id in 0..400 {
        board.item(id, id % 20);
    }
    board.choose("k3", Some(3));
    let mut failed = vec![];
    for (output, filter) in SELECTIVE.iter().enumerate() {
        let (seen, counts) = board.compare(&verified, output, BUDGET);
        assert!(seen.result.is_ok(), "{filter}: {seen:?}");
        // The compiler gives these forms one function over the whole list.
        let whole = [".length", ".find(", ".some("];
        if whole.iter().any(|form| filter.contains(form)) {
            continue;
        }
        // Twenty rows match. One more is tested for each class of rows.
        if counts.rows_scanned > 24 {
            failed.push(format!("{filter}: {}", counts.rows_scanned));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_filter_ends_at_the_same_fuel_as_a_full_read() {
    let filters: Vec<_> = SELECTIVE.into_iter().chain(BROAD).collect();
    let mut board = Board::new(&filters);
    let plan = board.plan.clone();
    let verified = verify_plan(&plan).unwrap();
    for (id, kind) in [1, 3, 0, 5, 3, 9].into_iter().enumerate() {
        board.item(id as u32, kind);
    }
    for chosen in [Some(3), None] {
        board.choose("k3", chosen);
        for (output, filter) in filters.iter().enumerate() {
            let (seen, _) = board.compare(&verified, output, BUDGET);
            assert!(seen.result.is_ok(), "{filter}: {seen:?}");
            for budget in 0..=seen.fuel {
                let (short, _) = board.compare(&verified, output, budget);
                assert_eq!(short.result.is_ok(), budget == seen.fuel, "{filter}");
            }
        }
    }
}

#[test]
fn a_filter_follows_every_change_of_its_rows_and_arguments() {
    let filters: Vec<_> = SELECTIVE.into_iter().chain(BROAD).collect();
    let mut board = Board::new(&filters);
    let plan = board.plan.clone();
    let verified = verify_plan(&plan).unwrap();
    let mut seed = 42_u64;
    let mut next = |bound: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 32) % bound
    };
    for id in 0..40 {
        board.item(id, next(6) as u32);
    }
    let items = board.relation("items");
    for step in 0..60 {
        let id = next(44) as u32;
        let key = RowKey {
            relation: items,
            id: row_id(id),
        };
        match step % 6 {
            0 => {
                board.world.rows.remove(&key);
                board.world.row_order.remove(&key);
            }
            1 => {
                let selected = ["k3", "", "ké", "kéké", "none"][next(5) as usize];
                board.choose(selected, [None, Some(1), Some(3)][next(3) as usize]);
            }
            2 if step > 6 => {
                let topic = RowKey {
                    relation: board.relation("topics"),
                    id: row_id(next(6) as u32),
                };
                board.world.rows.remove(&topic);
            }
            _ => board.item(id, next(6) as u32),
        }
        if step == 0 {
            board.choose("k3", None);
        }
        for output in 0..filters.len() {
            board.compare(&verified, output, BUDGET);
        }
    }
}

/// A row that the reader may not read ends the view in the same way whether
/// or not it matches, and one that only the reader may read gives its label.
#[test]
fn a_filter_shows_nothing_more_about_a_private_row() {
    #[derive(Clone, Copy, Debug)]
    enum Private {
        Row,
        Fields,
    }
    let filters: Vec<_> = SELECTIVE.into_iter().chain(BROAD).collect();
    let mut board = Board::new(&filters);
    let plan = board.plan.clone();
    let verified = verify_plan(&plan).unwrap();
    let items = board.relation("items");
    let mut label = |name: &str| {
        let confidentiality = vec![vec![Atom::User(name.into())]];
        let label = Label {
            confidentiality,
            ..Default::default()
        };
        board.labels.intern(label).unwrap()
    };
    let readers = [("bob", label("bob")), ("alice", label("alice"))];
    for (reader, secret) in readers {
        for private in [Private::Row, Private::Fields] {
            // Kinds 3 and 7 differ in every field that a filter compares, and
            // the lengths of their texts are the same.
            let seen = [3, 7].map(|kind| {
                for id in 0..40 {
                    board.item(id, id % 20);
                }
                board.item(1, kind);
                board.choose("k3", Some(3));
                let id = row_id(1);
                let key = RowKey {
                    relation: items,
                    id,
                };
                let row = board.world.rows.get_mut(&key).unwrap();
                match private {
                    Private::Row => row.existence = secret.clone(),
                    Private::Fields => {
                        for &field in board.plan.relations[&items].fields.keys() {
                            let absent = Datum::new(Value::Undefined, secret.clone());
                            row.fields.entry(field).or_insert(absent).label = secret.clone();
                        }
                    }
                }
                let outputs = 0..filters.len();
                outputs
                    .map(|output| board.compare(&verified, output, BUDGET).0)
                    .collect::<Vec<_>>()
            });
            for (output, filter) in filters.iter().enumerate() {
                let [matching, other] = [&seen[0][output], &seen[1][output]];
                if reader == "bob" {
                    assert_eq!(matching.result, other.result, "{filter} {private:?}");
                    assert_eq!(matching.refusal, other.refusal, "{filter} {private:?}");
                } else {
                    let (label, _) = matching.result.as_ref().unwrap();
                    assert_eq!(*label, secret, "{filter} {private:?}");
                }
            }
        }
    }
}

#[test]
fn zz_cpu() {
    #[repr(C)]
    #[derive(Debug)]
    struct Usage([u64; 40]);
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut Usage) -> i32;
    }
    let read = || {
        let mut usage = Usage([0; 40]);
        assert_eq!(0, unsafe {
            proc_pid_rusage(std::process::id() as i32, 4, &mut usage)
        });
        // ri_instructions follows the billed and serviced time and the five
        // logical and lifetime fields.
        usage
    };
    // Find the field that counts instructions: it grows in proportion to work.
    let a = read();
    let mut x = 0u64;
    for i in 0..100_000_000u64 {
        x = std::hint::black_box(x ^ i);
    }
    let b = read();
    let field = (0..40)
        .filter(|i| (100_000_000..4_000_000_000).contains(&(b.0[*i].wrapping_sub(a.0[*i]))))
        .collect::<Vec<_>>();
    println!(
        "ZC fields {field:?} {:?}",
        field.iter().map(|i| b.0[*i] - a.0[*i]).collect::<Vec<_>>()
    );
    let at: usize = std::env::var("ZC_FIELD").map_or(field[0], |v| v.parse().unwrap());
    let filters: Vec<_> = SELECTIVE[..18].iter().copied().chain(BROAD).collect();
    let n: u32 = std::env::var("ZC_ROWS").map_or(10_000, |v| v.parse().unwrap());
    let mut board = Board::new(&filters);
    let plan = board.plan.clone();
    let verified = verify_plan(&plan).unwrap();
    for id in 0..n {
        board.item(id, id % 20);
    }
    board.choose("k3", Some(3));
    let alice = session(&board.labels, "alice", 1);
    let identity = SpaceIdentity::new(&[8; 32]);
    let (bindings, authority) = Default::default();
    let ids: Vec<_> = (0..filters.len()).map(|o| board.query(o)).collect();
    let row = RowKey {
        relation: board.relation("items"),
        id: row_id(7),
    };
    for (output, filter) in filters.iter().enumerate() {
        let mut figures = vec![];
        for turn in 0..5 {
            if turn == 2 || turn == 3 {
                // One changed row.
                let old = board.world.rows.remove(&row).unwrap();
                board.world.rows.insert(row.clone(), old);
            }
            let world = &board.world;
            let evaluator =
                Evaluator::new(&verified, world, &alice, &identity, &bindings, &authority);
            let mut counts = EvalCounters::default();
            let before = read().0[at];
            let result = evaluator.available_query(
                ids[output],
                &[],
                &mut board.labels,
                100_000_000,
                &mut counts,
            );
            let after = read().0[at];
            let rows = result.map(|r| r.rows.len());
            figures.push(format!(
                "{:.2}M/{}",
                (after - before) as f64 / 1e6,
                counts.rows_scanned
            ));
            if turn == 0 {
                figures.insert(
                    0,
                    format!("{:?} bytes {}", rows.ok(), board.world.projection_bytes()),
                );
            }
        }
        println!("ZC {n} {filter} | {}", figures.join(" "));
    }
}
