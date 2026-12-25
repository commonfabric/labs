//! A list callback that asks where its row stands in a list reads the list
//! once for all rows.

use super::shared_rows::{List, board};
use super::*;
use commonfabric_core_kernel::IntegrityAtom;

/// The lists that the callbacks search, besides the one that they show.
const LISTS: &str = "
    const head = s.items.slice(0, 3);
    const twice = s.items.concat(s.items);
    const gaps = s.items.map(item => item.n > 1 ? item : undefined);";

/// What each row of `s.items` shows.
const ROWS: &[&str] = &[
    "s.items.indexOf(r) + 1",
    "s.items.lastIndexOf(r)",
    "s.items.indexOf(r) * 100 + s.items.indexOf(r) + s.items.indexOf(r)",
    "s.items.findIndex(item => item === r)",
    "s.items.some(item => r === item) ? 1 : 0",
    "s.items.includes(r) ? 1 : 0",
    // The rows after the third are not in this list.
    "head.indexOf(r)",
    "head.lastIndexOf(r)",
    "head.findIndex(item => item === r)",
    "head.includes(r) ? 1 : 0",
    // Each row is in this list two times.
    "twice.indexOf(r)",
    "twice.lastIndexOf(r)",
    "twice.findIndex(item => item === r)",
    "place(s.items, r)",
    "r.n > 2 ? s.items.indexOf(r) : -1",
];

/// Searches of a list whose first two elements are absent. Each compares every
/// element.
const GAPS: &[&str] = &[
    "gaps.indexOf(r)",
    "gaps.lastIndexOf(r)",
    "gaps.findIndex(item => item === r)",
    "gaps.includes(r) ? 1 : 0",
];

fn numbered(row: &str) -> List {
    let rows = format!("<ul>{{s.items.map(r => <li>{{{row}}}</li>)}}</ul>");
    board(LISTS, &rows, "/list/0")
}

impl List {
    fn add(&mut self, items: u16) {
        let app = &mut self.app;
        app.set_input("open", Value::Bool(true));
        for i in 0..items {
            let n = app.value(number(f64::from(i)));
            let key = app.supply("items", 1, &[("n", n.clone()), ("group", n)]);
            let row = app.world.rows.remove(&key).unwrap();
            app.world.partitions.remove(&key);
            let mut id = [0; 32];
            id[..2].copy_from_slice(&(i + 1).to_be_bytes());
            let key = RowKey {
                relation: key.relation,
                id: Id::from_bytes(id),
            };
            app.world.partitions.insert(key.clone(), vec![1]);
            app.world.rows.insert(key, row);
        }
    }

    /// Gives one row of the list a label of its own.
    fn label_item(&mut self, at: usize, label: &TimedLabel) {
        let relation = self.app.relation("items");
        let rows = self.app.world.rows.iter_mut();
        let mut rows = rows.filter(|(key, _)| key.relation == relation);
        rows.nth(at).unwrap().1.existence = label.clone();
    }
}

#[test]
fn a_page_numbers_a_thousand_rows_within_its_budget() {
    let mut list = numbered(ROWS[2]);
    list.add(1000);
    let output = list
        .app
        .query_with_budget(list.query, &mut EvalCounters::default(), 1_000_000);
    assert_eq!(output.unwrap().rows.len(), 1000);
}

#[test]
fn the_work_of_searching_for_each_row_grows_with_the_length_of_the_list() {
    for row in ROWS {
        let fuel = |items| {
            let mut list = numbered(row);
            list.add(items);
            list.fuel()
        };
        let (short, middle, long) = (fuel(20), fuel(40), fuel(80));
        // Each search costs a little more in a list of twice the length.
        assert!(
            long - middle < 2 * (middle - short) + 1000,
            "{row}: {short}, {middle}, {long}"
        );
    }
}

#[test]
fn a_position_and_its_label_match_a_search_of_the_whole_list() {
    let labels = |app: &mut Survey| {
        let user = |name: &str| vec![vec![Atom::User(name.into())]];
        let labels = [
            Label {
                confidentiality: user("alice"),
                integrity: vec![],
            },
            Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "alice".into(),
                    message_id: None,
                }],
            },
        ];
        labels.map(|label| app.labels.intern(label).unwrap())
    };
    for row in ROWS.iter().chain(GAPS) {
        for items in [0, 1, 6] {
            println!("{row}: {items}");
            let mut list = numbered(row);
            list.add(items);
            list.assert_matches_reference();
            for at in [0, 3] {
                for label in labels(&mut list.app) {
                    if at < usize::from(items) {
                        list.label_item(at, &label);
                        list.assert_matches_reference();
                    }
                }
            }
        }
    }
}
