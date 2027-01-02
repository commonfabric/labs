//! Generated lists over rows of which some are private (LABEL-35, LABEL-118).
//!
//! Each case is a random expression over a collection, and two states of the
//! collection that differ only in what Bob may not read. The test evaluates the
//! expression in three ways:
//!
//! - For Alice, who may read everything, by the shortcuts of the evaluator, by
//!   plain evaluation and by the reference interpreter. They have to agree, also
//!   after some rows changed. What their labels let Bob read has to be the same
//!   for both states.
//! - For Bob, who gets the same from both states.
//!
//! `LISTS_CASES` is the number of cases, and `LISTS_FROM` the first seed. Use them
//! for a longer run or to repeat one seed.
use super::{
    row_labels::{PUBLIC, Tasks, private, row_id},
    *,
};
use commonfabric_core_exec::{Reference, eval::QueryOutput};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_testgen::choices::Choices;
use std::fmt::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};

const SOURCE: &str = r#"
import {listWithSkip, pattern, type AllowListingSkip, type Default, type PatternState, UI} from "@commonfabric/pattern-language";
interface Task { text: string; rank: number; done: boolean; parent?: Task }
interface State { tasks: LIST; words: Default<string, "a"> }
export const Work = pattern((s: PatternState<State>) => ({ OUT }));
"#;

const TEXTS: [&str; 4] = ["a", "b", "c", ""];
/// The most rows of a state.
const ROWS: u16 = 6;

/// Writes expressions. `names` are the rows in reach, the innermost last.
struct Writer<'a>(&'a mut Choices);

impl Writer<'_> {
    fn fresh(names: &[&str]) -> &'static str {
        ["t", "u", "v", "w"][names.len()]
    }

    fn number(&mut self, names: &[&str]) -> String {
        let name = *self.0.pick(names);
        match self.0.below(8) {
            0..=3 => format!("{name}.rank"),
            4 => format!("({name}.parent?.rank ?? 7)"),
            5 if names.len() < 3 => format!("{}.length", self.list(names, false)),
            6 => format!("({} ? 1 : 0)", self.test(names)),
            _ => self.0.below(5).to_string(),
        }
    }

    fn text(&mut self, names: &[&str]) -> String {
        let name = *self.0.pick(names);
        match self.0.below(7) {
            0..=2 => format!("{name}.text"),
            3 => format!("({name}.parent?.text ?? \"none\")"),
            4 => "s.words".into(),
            5 => format!("`${{{name}.text}}!`"),
            _ => format!("{:?}", self.0.pick(&TEXTS)),
        }
    }

    fn test(&mut self, names: &[&str]) -> String {
        let name = *names.last().unwrap();
        match self.0.below(12) {
            0 => format!("{name}.text === {}", self.text(names)),
            1 => format!("{name}.text !== {}", self.text(names)),
            2 => format!("{name}.rank === {}", self.number(names)),
            3 => format!("{name}.rank > {}", self.number(names)),
            4 => format!("{name}.done"),
            5 => format!("!({})", self.test(names)),
            6 => format!("({} && {})", self.test(names), self.test(names)),
            7 => format!("({} || {})", self.test(names), self.test(names)),
            // A row keeps the label of a field that it reads and then does not use,
            // as in `undefined === t.text`. The reference interpreter drops it, so
            // no field is on the right side here.
            8 => format!("{name}.parent?.text === {:?}", self.0.pick(&TEXTS)),
            9 if names.len() > 1 => format!("{name}.parent === {}", names[names.len() - 2]),
            10 if names.len() < 3 => {
                let inner = Self::fresh(names);
                let list = self.list(names, false);
                let method = *self.0.pick(&["some", "every"]);
                let names = [names, &[inner]].concat();
                format!("{list}.{method}(({inner}) => {})", self.test(&names))
            }
            _ => format!("{name}.text.includes({})", self.text(names)),
        }
    }

    /// A list of stored rows.
    fn list(&mut self, names: &[&str], skip: bool) -> String {
        let name = Self::fresh(names);
        let mut list = match names.is_empty() && skip {
            true => "listWithSkip(s.tasks)".to_owned(),
            false => "s.tasks".to_owned(),
        };
        for _ in 0..self.0.below(3) {
            match self.0.below(5) {
                0..=2 => {
                    let names = [names, &[name]].concat();
                    write!(list, ".filter(({name}) => {})", self.test(&names)).unwrap();
                }
                3 => {
                    let order = *self.0.pick(&[
                        "a.rank - b.rank",
                        "b.rank - a.rank",
                        "a.text < b.text ? -1 : a.text > b.text ? 1 : 0",
                    ]);
                    write!(list, ".toSorted((a, b) => {order})").unwrap();
                }
                _ => {
                    let window = *self.0.pick(&["0, 2", "1", "-2", "1, 3"]);
                    write!(list, ".slice({window})").unwrap();
                }
            }
        }
        list
    }

    /// A list that the page renders, without the rows that its reader may not see.
    fn view(&mut self) -> String {
        let list = self.list(&[], true);
        let [number, text] = [self.number(&["t"]), self.text(&["t"])];
        format!("[UI]: <main>{{{list}.map((t) => <p>{{{number}}} {{{text}}}</p>)}}</main>")
    }

    fn output(&mut self) -> String {
        let list = self.list(&[], false);
        let names = ["t"];
        let output = match self.0.below(14) {
            0 => list,
            1..=3 => format!(
                "{list}.map((t) => ({{ n: {}, v: {} }}))",
                self.number(&names),
                self.text(&names)
            ),
            4 => format!("{list}.map((t) => {})", self.text(&names)),
            5 => format!("{list}.length"),
            6 => format!("{list}.find((t) => {})?.rank", self.test(&names)),
            7 => format!("{list}.some((t) => {})", self.test(&names)),
            8 => format!("{list}.every((t) => {})", self.test(&names)),
            9 => format!("{list}.reduce((n, t) => n + {}, 0)", self.number(&names)),
            10 => format!("{list}.at({})?.text", self.0.below(3) as i64 - 1),
            11 => format!(
                "{list}.flatMap((t) => {} ? [{}] : [])",
                self.test(&names),
                self.number(&names)
            ),
            12 => format!("[...new Set({list}.map((t) => {}))]", self.text(&names)),
            _ => format!("{list}.map((t) => {}).join(\",\")", self.text(&names)),
        };
        format!("out: {output}")
    }
}

/// Fills two worlds with rows. Bob may not read the values that differ.
fn worlds(choices: &mut Choices, tasks: &mut Tasks) -> [World; 2] {
    let relation = tasks.relation();
    let names = tasks.lock.fields[&relation.0].active.clone();
    let key = |id: u16| RowKey {
        relation,
        id: row_id(id),
    };
    let public = tasks.labels.intern(PUBLIC).unwrap();
    let hidden = tasks.labels.intern(private()).unwrap();
    let mut worlds = [tasks.world.clone(), tasks.world.clone()];
    // Where a row can be private, so is the number of rows.
    let private_rows = choices.chance(40);
    if private_rows {
        for world in &mut worlds {
            world.existence_ceilings.insert(relation, hidden.clone());
        }
    }
    let rate = *choices.pick(&[2, 8, 25]);
    for id in 0..ROWS {
        let withheld = private_rows && choices.chance(35);
        let existence = if withheld { &hidden } else { &public };
        // Private data can also decide the place of a row that Bob may read.
        let moved = withheld || choices.chance(rate / 2);
        let order = choices.below(4) as u64;
        let labels: Vec<_> = (0..4).map(|_| withheld || choices.chance(rate)).collect();
        let shared = values(choices, &key);
        let mut present = [!choices.chance(10); 2];
        for (i, world) in worlds.iter_mut().enumerate() {
            if withheld {
                present[i] = choices.chance(70);
            }
            if !present[i] {
                continue;
            }
            let own = values(choices, &key);
            let fields = ["text", "rank", "done", "parent"];
            let mut row = Row {
                existence: existence.clone(),
                fields: Default::default(),
            };
            for (at, name) in fields.into_iter().enumerate() {
                let (value, label) = match labels[at] {
                    true => (&own[at], &hidden),
                    false => (&shared[at], &public),
                };
                row.fields.insert(
                    FieldId(names[name]),
                    Datum::new(value.clone(), label.clone()),
                );
            }
            let (place, label) = match moved {
                true => (choices.below(4) as u64, &hidden),
                false => (order, &public),
            };
            world.partitions.insert(key(id), vec![1]);
            world.row_order.insert(key(id), (place, label.clone()));
            world.rows.insert(key(id), row);
        }
    }
    worlds
}

fn values(choices: &mut Choices, key: &impl Fn(u16) -> RowKey) -> [Value; 4] {
    let parent = match choices.chance(50) {
        true => Value::Reference(Reference::Row(key(choices.below(ROWS.into()) as u16))),
        false => Value::Undefined,
    };
    [
        Value::Text((*choices.pick(&TEXTS)).into()),
        Value::Number(Number::new(choices.below(5) as f64)),
        Value::Bool(choices.chance(50)),
        parent,
    ]
}

/// What Bob gets for his page, and the fuel of a list that he gets.
fn bob(tasks: &mut Tasks, view: bool) -> (String, Option<u64>) {
    // A page reads the list that it shows, which has no parameters.
    let mut queries = tasks.plan.views.values().map(|view| view.query);
    let shown = queries.rfind(|query| tasks.plan.queries[query].parameters.is_empty());
    let query = shown.unwrap_or_else(|| tasks.query());
    let verified = verify_plan(&tasks.plan).unwrap();
    let bob = session(&tasks.labels, "bob", 1);
    let identity = SpaceIdentity::new(&[8; 32]);
    let (bindings, authority) = Default::default();
    let audit = |_: &RowKey| Ok(());
    let mut evaluator = Evaluator::new(
        &verified,
        &tasks.world,
        &bob,
        &identity,
        &bindings,
        &authority,
    );
    evaluator.audit = Some(&audit);
    let mut counts = EvalCounters::default();
    let labels = &mut tasks.labels;
    let output = match view {
        true => evaluator
            .available_query(query, &[], labels, 1_000_000, &mut counts)
            .map_err(|failed| {
                // A reader learns the reason only if they may read its label.
                match labels.can_access_id(bob.clearance(), &failed.label) {
                    Ok(true) => format!("{:?}", failed.reason),
                    _ => "refused".into(),
                }
            }),
        false => evaluator
            .query(query, &[], labels, 1_000_000, &mut counts)
            .map_err(|refusal| format!("{refusal:?}")),
    };
    let denied = counts.clearance_denied;
    match output {
        Ok(QueryOutput {
            rows, existence, ..
        }) => {
            let rows: Vec<_> = rows.into_iter().map(|row| (row.id, row.record)).collect();
            (format!("{rows:?} {existence:?}"), Some(counts.fuel_used))
        }
        Err(error) => (format!("{error} {denied}"), None),
    }
}

/// Changes some rows in place, as commits between two reads do.
fn edit(choices: &mut Choices, tasks: &mut Tasks) {
    let relation = tasks.relation();
    let names = tasks.lock.fields[&relation.0].active.clone();
    let keys: Vec<_> = tasks.world.rows.keys().cloned().collect();
    for key in keys {
        if !choices.chance(40) {
            continue;
        }
        let new = values(choices, &|id| RowKey {
            relation,
            id: row_id(id),
        });
        let at = choices.below(4);
        let name = ["text", "rank", "done", "parent"][at];
        let field = FieldId(names[name]);
        let row = tasks.world.rows.get_mut(&key).unwrap();
        let label = row.fields[&field].label.clone();
        row.fields.insert(field, Datum::new(new[at].clone(), label));
    }
}

/// Prints the rows of both states. A value that Bob may not read has a `#`.
fn describe(worlds: &[World; 2], tasks: &Tasks, hidden: &TimedLabel) -> String {
    let fields = tasks.lock.fields[&tasks.relation().0].active.clone();
    let mut text = String::new();
    let mark = |label: &TimedLabel| if label == hidden { "#" } else { "" };
    for world in worlds {
        text += "state\n";
        for (key, row) in &world.rows {
            let (place, label) = &world.row_order[key];
            let id = key.id.as_bytes()[1];
            let (row_mark, place_mark) = (mark(&row.existence), mark(label));
            write!(text, "  {row_mark}row {id} at {place_mark}{place}:").unwrap();
            for name in ["text", "rank", "done", "parent"] {
                let field = &row.fields[&FieldId(fields[name])];
                let value = match &*field.value {
                    Value::Text(text) => format!("{:?}", String::from_utf8_lossy(text.index_key())),
                    Value::Number(number) => f64::from_bits(number.bits()).to_string(),
                    Value::Bool(value) => value.to_string(),
                    Value::Reference(Reference::Row(key)) => key.id.as_bytes()[1].to_string(),
                    _ => "none".into(),
                };
                write!(text, " {name} {}{value}", mark(&field.label)).unwrap();
            }
            text.push('\n');
        }
    }
    text
}

#[derive(Debug, Default)]
struct Seen {
    cases: u64,
    skipping: u64,
    shown: u64,
    refused: u64,
}

fn compare(seed: u64, seen: &mut Seen) {
    let choices = &mut Choices::seeded(seed);
    let skip = choices.chance(40);
    let mut writer = Writer(choices);
    let out = if skip { writer.view() } else { writer.output() };
    let list = if skip {
        "AllowListingSkip<Task[]>"
    } else {
        "Task[]"
    };
    let source = SOURCE.replace("LIST", list).replace("OUT", &out);
    seen.cases += 1;
    let compiled =
        try_compile_pattern(&source).unwrap_or_else(|e| panic!("seed {seed}: {out}: {e}"));
    seen.skipping += u64::from(skip);
    let mut tasks = Tasks::with_plan(*compiled);
    let worlds = worlds(choices, &mut tasks);
    let hidden = tasks.labels.intern(private()).unwrap();
    let states = |tasks: &Tasks| describe(&worlds, tasks, &hidden);
    let mut alice = vec![];
    let mut others = vec![];
    for world in &worlds {
        tasks.world = world.clone();
        let run = catch_unwind(AssertUnwindSafe(|| {
            if skip {
                return None;
            }
            let first = tasks.list().is_ok().then(|| tasks.seen());
            edit(choices, &mut tasks);
            let _ = tasks.list();
            first
        }));
        alice.push(run.unwrap_or_else(|_| panic!("seed {seed}: {out}\n{}", states(&tasks))));
        tasks.world = world.clone();
        others.push([bob(&mut tasks, false), bob(&mut tasks, true)]);
    }
    if let [Some(one), Some(other)] = &alice[..] {
        assert_eq!(one, other, "seed {seed}: {out}\n{}", states(&tasks));
    }
    for (one, other) in others[0].iter().zip(&others[1]) {
        assert_eq!(
            one.0,
            other.0,
            "seed {seed}, Bob: {out}\n{}",
            states(&tasks)
        );
        // A list that leaves out rows is charged for them too.
        if !skip {
            assert_eq!(
                one.1,
                other.1,
                "seed {seed}, fuel: {out}\n{}",
                states(&tasks)
            );
        }
    }
    match others[0][0].1 {
        Some(_) => seen.shown += 1,
        None => seen.refused += 1,
    }
}

#[test]
fn a_generated_list_shows_nothing_of_what_its_reader_may_not_read() {
    let number = |name: &str, default: u64| {
        std::env::var(name).map_or(default, |text| text.parse().unwrap())
    };
    let from = number("LISTS_FROM", 0);
    let cases = number("LISTS_CASES", 300);
    let mut seen = Seen::default();
    for seed in from..from + cases {
        compare(seed, &mut seen);
    }
    println!("{seen:?}");
    if cases >= 300 {
        assert!(seen.skipping > 0 && seen.shown > 0 && seen.refused > 0);
    }
}
