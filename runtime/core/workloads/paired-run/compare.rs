//! Compares the page before the answer to a press with the page after it.

use super::page::Element;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    /// The page before the answer is the page after it, and the press changed it.
    Equal,
    /// The press changed nothing that the page shows.
    Unchanged,
    /// Nothing changed before the answer.
    Waited,
    /// A part of the page changed before the answer and the rest with it.
    Partly,
    /// The page showed something that it shows neither before the press nor
    /// after the answer.
    Different,
    /// The program cannot repeat the step, or the server decided otherwise than
    /// the test expects.
    NotReached,
    /// The page or its session ended, and the rest of the test did not run.
    Lost,
}

/// What an element shows, by name. The sign that a control waits is left out.
type Parts = BTreeMap<String, String>;

fn parts(element: &Element) -> Parts {
    let mut parts = BTreeMap::from([
        ("tag".into(), element.tag.clone()),
        ("text".into(), element.own.clone()),
        ("value".into(), element.value.to_string()),
        ("checked".into(), element.checked.to_string()),
    ]);
    let attributes = element.attributes.iter();
    let attributes = attributes.filter(|(name, _)| *name != "aria-busy");
    parts.extend(attributes.map(|(name, value)| (name.clone(), value.clone())));
    let properties = element.properties.iter();
    parts.extend(properties.map(|(name, value)| (format!(".{name}"), value.to_string())));
    parts
}

/// A page as the numbers of its elements in order, and what each one shows.
struct Shown {
    order: Vec<u32>,
    elements: BTreeMap<u32, Parts>,
}

impl Shown {
    fn new(page: &[Element]) -> Self {
        Self {
            order: page.iter().map(|element| element.number).collect(),
            elements: page.iter().map(|e| (e.number, parts(e))).collect(),
        }
    }

    fn list(&self) -> Vec<&Parts> {
        self.order
            .iter()
            .map(|number| &self.elements[number])
            .collect()
    }

    /// Whether the elements that are on both pages have the same order.
    fn in_order_of(&self, other: &Shown) -> bool {
        let common = |page: &Shown, with: &Shown| -> Vec<u32> {
            let order = page.order.iter().copied();
            order.filter(|n| with.elements.contains_key(n)).collect()
        };
        common(self, other) == common(other, self)
    }
}

/// Returns the class of a press and, if the pages differ, how. A line starts
/// with the element and names what it showed before the press, before the
/// answer and after it.
pub fn compare(
    before: &[Element],
    predicted: &[Element],
    settled: &[Element],
) -> (Class, Vec<String>) {
    let [first, early, last] = [before, predicted, settled].map(Shown::new);
    if early.list() == last.list() {
        let changed = first.list() != last.list();
        let class = if changed {
            Class::Equal
        } else {
            Class::Unchanged
        };
        return (class, vec![]);
    }
    let mut wrong = vec![];
    let mut missing = vec![];
    let numbers: BTreeSet<u32> = [&first, &early, &last]
        .iter()
        .flat_map(|page| page.order.iter().copied())
        .collect();
    for number in numbers {
        let [a, b, c] = [&first, &early, &last].map(|page| page.elements.get(&number));
        let Some(shown) = b else {
            if let Some(later) = c {
                missing.push(format!("{number} absent, then {later:?}"));
            }
            continue;
        };
        // The answer can put another element in the place of this one.
        if a.is_none() && c.is_none() {
            if !last.elements.values().any(|other| other == shown) {
                wrong.push(format!("{number} only before the answer: {shown:?}"));
            }
            continue;
        }
        let names: BTreeSet<_> = [a, b, c]
            .into_iter()
            .flatten()
            .flat_map(|p| p.keys())
            .collect();
        for name in names {
            let [x, y, z] = [a, b, c].map(|part| part.and_then(|part| part.get(name)));
            let line = || format!("{number} <{}> {name}: {x:?} {y:?} {z:?}", shown["tag"]);
            // Of an element that the answer removes, nothing says what it
            // would show.
            if c.is_some() && y != z && (a.is_none() || y != x) {
                wrong.push(line());
            } else if c.is_none() || y != z {
                missing.push(line());
            }
        }
    }
    if first.list() == early.list() {
        return (Class::Waited, missing);
    }
    if !early.in_order_of(&first) && !early.in_order_of(&last) {
        wrong.push("an order of neither page".into());
    }
    if !wrong.is_empty() {
        return (Class::Different, wrong);
    }
    (Class::Partly, missing)
}
