//! The types of regular expressions and of their matches (LANG-152).

use super::*;
use commonfabric_core_oplib::collections::regexp_groups;

/// A regular expression literal as the types see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Regex {
    pub groups: Rc<[Group]>,
    pub global: bool,
}

/// A group of a regular expression that captures text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub name: Option<String>,
    /// Whether the group takes part in every match.
    pub certain: bool,
}

impl Regex {
    /// Reads the groups of a literal. One that the operation library refuses
    /// has none here, and lowering reports it.
    pub fn new(source: &str, flags: &str) -> Self {
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        let groups = regexp_groups(&units(source), &units(flags)).unwrap_or_default();
        Self {
            groups: groups
                .into_iter()
                .map(|group| Group {
                    name: group.name.map(|name| String::from_utf16_lossy(&name)),
                    certain: group.certain,
                })
                .collect(),
            global: flags.contains('g'),
        }
    }

    /// Whether every text that a match or a split gives is present.
    pub fn certain(&self) -> bool {
        self.groups.iter().all(|group| group.certain)
    }
}

/// The type of a match's text at `index`, where 0 is the whole match. None if
/// the expression has no such group.
pub(crate) fn group_type(groups: &[Group], index: usize) -> Option<Ty> {
    match index.checked_sub(1) {
        None => Some(T::String),
        Some(index) => groups.get(index).map(|group| {
            if group.certain {
                T::String
            } else {
                T::String.optional()
            }
        }),
    }
}

/// The type of `groups` in a match. Reading it needs `?.`, as it does in
/// TypeScript.
pub(crate) fn named_groups(groups: &[Group]) -> Ty {
    let fields = groups.iter().enumerate().filter_map(|(index, group)| {
        let name = group.name.clone()?;
        Some((name, Field::new(group_type(groups, index + 1)?)))
    });
    T::Record(Rc::new(fields.collect())).optional()
}

impl<'a> Checker<'a, '_> {
    /// The type of `text.match`, `text.matchAll`, `text.search` and
    /// `regexp.exec`, whose argument or receiver is `regex`.
    pub(super) fn matched(&self, method: &str, regex: &Ty, s: Span) -> Result<Ty> {
        let T::Regex(regex) = regex else {
            return Err(self.error(
                s,
                &format!(
                    "`{method}` takes a regular expression, such as /a/. A text is not \
                     converted to one. Use `includes`, `indexOf` or `split` for a text"
                ),
            ));
        };
        let one = T::Match(regex.groups.clone());
        Ok(match method {
            "search" => T::Number,
            "matchAll" if !regex.global => {
                return Err(self.error(
                    s,
                    "`matchAll` needs a regular expression with the flag g, such as /a/g",
                ));
            }
            "matchAll" => one.array(),
            "match" if regex.global => T::Nullable(T::String.array().into()),
            _ => T::Nullable(one.into()),
        })
    }

    pub(super) fn match_member(&self, groups: &[Group], name: &str, s: Span) -> Result<Ty> {
        Ok(match name {
            "length" | "index" => T::Number,
            "input" => T::String,
            "groups" if groups.iter().any(|group| group.name.is_some()) => named_groups(groups),
            "groups" => {
                return Err(self.error(
                    s,
                    "the regular expression has no group with a name. Write one as (?<name>...)",
                ));
            }
            "at" => T::Method(T::Match(groups.into()).into(), name.into()),
            _ => {
                return Err(self.error(
                    s,
                    &format!(
                        "a match has no `{name}` here. Read its texts by number, such as \
                         `match[1]`, or use `index`, `input`, `length` or `groups`"
                    ),
                ));
            }
        })
    }

    pub(super) fn match_text(&self, groups: &[Group], index: &Ty, s: Span) -> Result<Ty> {
        let T::Numeric(number) = index else {
            return Err(self.error(s, "read a group of a match by a constant number"));
        };
        number
            .parse()
            .ok()
            .and_then(|index| group_type(groups, index))
            .ok_or_else(|| {
                self.error(
                    s,
                    &format!(
                        "the regular expression has {} groups, so its match has no text at \
                         {number}",
                        groups.len()
                    ),
                )
            })
    }
}
