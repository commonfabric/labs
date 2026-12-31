//! Compares the page before the answer to a press with the page after it.

use super::page::Element;
use std::collections::BTreeMap;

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
    /// The page showed something that neither page before nor after it shows.
    Different,
}

/// An element without what tells nothing about the result of a press.
fn shown(element: &Element) -> String {
    let mut attributes = element.attributes.clone();
    attributes.retain(|name, _| name != "aria-busy");
    let properties = &element.properties;
    let state = (&element.own, &element.value, element.checked);
    format!("<{} {attributes:?} {properties:?}> {state:?}", element.tag)
}

fn count(page: &[Element]) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for element in page {
        *found.entry(shown(element)).or_default() += 1;
    }
    found
}

/// Returns the class of a press and, if the pages differ, how.
pub fn compare(
    before: &[Element],
    predicted: &[Element],
    settled: &[Element],
) -> (Class, Vec<String>) {
    let order = |page: &[Element]| page.iter().map(shown).collect::<Vec<_>>();
    let (first, early, last) = (order(before), order(predicted), order(settled));
    if early == last {
        let class = match first == last {
            true => Class::Unchanged,
            false => Class::Equal,
        };
        return (class, vec![]);
    }
    let (first_count, early_count, last_count) = (count(before), count(predicted), count(settled));
    let mut wrong = vec![];
    let mut missing = vec![];
    let mut names: Vec<_> = first_count.keys().chain(early_count.keys()).collect();
    names.extend(last_count.keys());
    names.sort();
    names.dedup();
    for name in names {
        let of = |page: &BTreeMap<String, usize>| page.get(name).copied().unwrap_or(0);
        let (a, b, c) = (of(&first_count), of(&early_count), of(&last_count));
        if b < a.min(c) || b > a.max(c) {
            wrong.push(format!("{a} {b} {c} {name}"));
        } else if b != c {
            missing.push(format!("{a} {b} {c} {name}"));
        }
    }
    if first == early {
        return (Class::Waited, missing);
    }
    if !wrong.is_empty() {
        return (Class::Different, wrong);
    }
    if missing.is_empty() {
        return (Class::Different, vec!["another order".into()]);
    }
    (Class::Partly, missing)
}
