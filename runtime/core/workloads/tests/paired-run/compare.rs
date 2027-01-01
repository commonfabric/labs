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
    /// The program cannot repeat the step, or does not find what the step needs.
    LeftOut,
    /// The server, the page or the connection failed, and the rest of the test
    /// did not run.
    Failed,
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
    // The elements that the page gets only with the answer.
    let with_answer = last.elements.iter();
    let with_answer = with_answer.filter(|(number, _)| !early.elements.contains_key(number));
    let mut with_answer: Vec<&Parts> = with_answer.map(|(_, shown)| shown).collect();
    let numbers: BTreeSet<u32> = [&first, &early, &last]
        .iter()
        .flat_map(|page| page.order.iter().copied())
        .collect();
    for number in numbers {
        let [a, b, c] = [&first, &early, &last].map(|page| page.elements.get(&number));
        let Some(shown) = b else {
            if let (Some(shown), Some(_)) = (a, c) {
                wrong.push(format!("{number} absent before the answer: {shown:?}"));
            } else if let Some(later) = c {
                missing.push(format!("{number} absent, then {later:?}"));
            }
            continue;
        };
        // The answer can put another element in the place of this one, and each
        // element takes one place.
        if a.is_none() && c.is_none() {
            match with_answer.iter().position(|other| *other == shown) {
                Some(index) => drop(with_answer.swap_remove(index)),
                None => wrong.push(format!("{number} only before the answer: {shown:?}")),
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
            // A link whose address the page does not have yet shows as its text.
            let mut later = with_answer.iter();
            let linked = name == "text" && later.any(|new| new["tag"] == "a" && new.get(name) == y);
            // Of an element that the answer removes, nothing says what it
            // would show.
            if c.is_some() && y != z && (a.is_none() || y != x) && !linked {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// A page with a paragraph for each text, numbered in order from one.
    fn page(texts: &[&str]) -> Vec<Element> {
        let numbered = (1..).zip(texts);
        let paragraph = |(number, text): (u32, &&str)| Element {
            number,
            tag: "p".into(),
            text: text.to_string(),
            own: text.to_string(),
            attributes: BTreeMap::new(),
            properties: BTreeMap::new(),
            value: Value::Null,
            checked: false,
            events: vec![],
        };
        numbered.map(paragraph).collect()
    }

    #[test]
    fn a_press_is_classed_by_what_the_answer_still_changes() {
        for (before, predicted, settled, class) in [
            (vec!["1"], vec!["2"], vec!["2"], Class::Equal),
            (vec!["1"], vec!["1"], vec!["1"], Class::Unchanged),
            (vec!["1"], vec!["1"], vec!["2"], Class::Waited),
            (
                vec!["1", "a"],
                vec!["2", "a"],
                vec!["2", "b"],
                Class::Partly,
            ),
            (vec!["1"], vec!["3"], vec!["2"], Class::Different),
            (vec!["1"], vec!["1", "new"], vec!["2"], Class::Different),
            (vec!["1"], vec!["1", ""], vec!["1", "new"], Class::Different),
            (vec!["1"], vec!["1", "1"], vec!["1"], Class::Different),
            (vec!["1", "a"], vec!["1"], vec!["1", "a"], Class::Different),
            (vec!["1", "a"], vec!["1"], vec!["1"], Class::Equal),
        ] {
            let pages = [&before, &predicted, &settled].map(|texts| page(texts));
            let (found, detail) = compare(&pages[0], &pages[1], &pages[2]);
            assert_eq!(
                found, class,
                "{before:?} {predicted:?} {settled:?}: {detail:?}"
            );
        }
    }

    #[test]
    fn a_text_that_becomes_a_link_is_a_missing_part() {
        for (link, class) in [("new", Class::Partly), ("other", Class::Different)] {
            let mut settled = page(&["", link]);
            settled[1].tag = "a".into();
            let (found, detail) = compare(&page(&[]), &page(&["new"]), &settled);
            assert_eq!(found, class, "{link}: {detail:?}");
        }
    }

    #[test]
    fn an_order_of_neither_page_is_different() {
        let [first, second, third] = [0, 1, 2].map(|i| page(&["a", "b", "c"])[i].clone());
        let before = [first.clone(), second.clone(), third.clone()];
        let settled = [second.clone(), first.clone(), third.clone()];
        let predicted = [third, second, first];
        let (class, _) = compare(&before, &predicted, &settled);
        assert_eq!(class, Class::Different);
    }
}
