//! DATA-82 immutable UTF-16 creation coordinates and connected insertion groups.

#[cfg(any(feature = "serde", not(target_arch = "wasm32")))]
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type SpanToken = [u8; 16];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", not(target_arch = "wasm32")),
    derive(Serialize, Deserialize)
)]
pub enum Side {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", not(target_arch = "wasm32")),
    derive(Serialize, Deserialize)
)]
pub struct Anchor {
    pub span_token: SpanToken,
    pub coord: u32,
    pub side: Side,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(feature = "serde", not(target_arch = "wasm32")),
    derive(Serialize, Deserialize)
)]
pub enum Slice {
    Surviving { coord_start: u32, text: Vec<u16> },
    Deleted { coord_start: u32, len: u32 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(feature = "serde", not(target_arch = "wasm32")),
    derive(Serialize, Deserialize)
)]
pub struct Span {
    pub base_offset: u32,
    pub anchor: Option<Anchor>,
    pub slices: Vec<Slice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delta {
    pub span_token: SpanToken,
    pub base_offset: u32,
    pub coord_start: u32,
    pub len: u32,
}

impl Delta {
    pub fn anchor(self, index: u32, side: Side) -> Option<Anchor> {
        if index >= self.len {
            return None;
        }
        Some(Anchor {
            span_token: self.span_token,
            coord: self.coord_start.checked_add(index)?,
            side,
        })
    }
}

#[derive(Default)]
struct Pending {
    anchor: Option<Anchor>,
    units: Vec<(u32, Option<u16>)>,
}

/// One coordinate counter covers every insertion site in the same action.
#[derive(Default)]
pub struct Coalescer {
    next: u32,
    sites: BTreeMap<u32, Pending>,
}

impl Coalescer {
    /// Splices visible units at a durable insertion site. Deleted coordinates
    /// stay in place, including when a later insertion uses the same boundary.
    pub fn splice(
        &mut self,
        base_offset: u32,
        range: std::ops::Range<u32>,
        insert: &[u16],
        anchor: Option<Anchor>,
    ) -> Option<()> {
        if range.start > range.end {
            return None;
        }
        let next = self.next.checked_add(insert.len().try_into().ok()?)?;
        let units = self
            .sites
            .get(&base_offset)
            .map_or(&[][..], |s| s.units.as_slice());
        let boundary = |index: u32| {
            let mut visible = 0;
            for (i, (_, value)) in units.iter().enumerate() {
                if value.is_some() {
                    if visible == index {
                        return Some(i);
                    }
                    visible += 1;
                }
            }
            (visible == index).then_some(units.len())
        };
        let from = boundary(range.start)?;
        let to = boundary(range.end)?;
        if from == to && insert.is_empty() {
            return Some(());
        }
        let site = self.sites.entry(base_offset).or_default();
        if site.units.is_empty() {
            site.anchor = anchor
        } else if anchor.is_some() && site.anchor != anchor {
            return None;
        }
        for (_, v) in &mut site.units[from..to] {
            *v = None
        }
        site.units.splice(
            from..from,
            (self.next..next).zip(insert.iter().copied().map(Some)),
        );
        self.next = next;
        Some(())
    }

    pub fn spans(&self) -> Vec<Span> {
        self.sites
            .iter()
            .map(|(&base_offset, s)| {
                let mut slices = Vec::new();
                for &(coord, value) in &s.units {
                    match (slices.last_mut(), value) {
                        (Some(Slice::Surviving { coord_start, text }), Some(v))
                            if *coord_start + text.len() as u32 == coord =>
                        {
                            text.push(v)
                        }
                        (Some(Slice::Deleted { coord_start, len }), None)
                            if *coord_start + *len == coord =>
                        {
                            *len += 1
                        }
                        (_, Some(v)) => slices.push(Slice::Surviving {
                            coord_start: coord,
                            text: vec![v],
                        }),
                        (_, None) => slices.push(Slice::Deleted {
                            coord_start: coord,
                            len: 1,
                        }),
                    }
                }
                Span {
                    base_offset,
                    anchor: s.anchor,
                    slices,
                }
            })
            .collect()
    }
}

impl Span {
    pub fn deltas(&self, span_token: SpanToken) -> impl Iterator<Item = Delta> + '_ {
        self.slices.iter().filter_map(move |s| match s {
            Slice::Surviving { coord_start, text } => Some(Delta {
                span_token,
                base_offset: self.base_offset,
                coord_start: *coord_start,
                len: text.len() as u32,
            }),
            Slice::Deleted { .. } => None,
        })
    }

    /// Resolves a coordinate to a slice ordinal and a boundary in that slice.
    pub fn resolve(&self, anchor: Anchor) -> Option<(u32, u32)> {
        self.slices.iter().enumerate().find_map(|(i, s)| {
            let (start, len, deleted) = match s {
                Slice::Surviving { coord_start, text } => (*coord_start, text.len() as u32, false),
                Slice::Deleted { coord_start, len } => (*coord_start, *len, true),
            };
            let index = anchor.coord.checked_sub(start)?;
            (index < len).then(|| {
                (
                    i as u32,
                    if deleted {
                        0
                    } else {
                        index + u32::from(anchor.side == Side::After)
                    },
                )
            })
        })
    }
}

/// Validates that slices partition the action's creation space exactly once.
pub fn valid(spans: &[Span]) -> bool {
    let mut ranges = Vec::new();
    for span in spans {
        if span.slices.is_empty() {
            return false;
        }
        for s in &span.slices {
            let (start, len) = match s {
                Slice::Surviving { coord_start, text } => (*coord_start, text.len() as u64),
                Slice::Deleted { coord_start, len } => (*coord_start, u64::from(*len)),
            };
            ranges.push((u64::from(start), len));
        }
    }
    ranges.sort_unstable();
    let mut next = 0;
    for (start, len) in ranges {
        if start != next || len == 0 {
            return false;
        }
        next += len;
    }
    next > 0 && next <= u64::from(u32::MAX)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unit {
    pub token: SpanToken,
    pub coord: u32,
    pub value: u16,
}

/// Orders one shared offset in commit order. Missing parents are virtual
/// roots shared by all their children. The explicit stack bounds call depth.
pub fn layout(commits: &[(SpanToken, &Span)]) -> Option<Vec<Unit>> {
    let mut by_token = BTreeMap::new();
    for &(token, span) in commits {
        if by_token.insert(token, span).is_some() {
            return None;
        }
    }
    let mut roots = BTreeMap::new();
    let mut groups = Vec::new();
    type Attachments = BTreeMap<(u32, u32, u32, Side), Vec<SpanToken>>;
    let mut children: BTreeMap<SpanToken, Attachments> = BTreeMap::new();
    let mut orphans: BTreeMap<SpanToken, Vec<SpanToken>> = BTreeMap::new();
    for &(token, span) in commits {
        let mut root = token;
        let mut path = BTreeSet::new();
        while let Some(parent) = by_token.get(&root).and_then(|s| s.anchor) {
            if let Some(&known) = roots.get(&root) {
                root = known;
                break;
            }
            if !path.insert(root) {
                return None;
            }
            root = parent.span_token;
        }
        if !roots.contains_key(&root) {
            groups.push(root)
        }
        roots.insert(root, root);
        for member in path {
            roots.insert(member, root);
        }
        if let Some(a) = span.anchor {
            if let Some(parent) = by_token.get(&a.span_token) {
                let (i, offset) = parent.resolve(a)?;
                children
                    .entry(a.span_token)
                    .or_default()
                    .entry((i, offset, a.coord, a.side))
                    .or_default()
                    .push(token);
            } else {
                orphans.entry(a.span_token).or_default().push(token)
            }
        }
    }
    enum Task {
        Visit(SpanToken),
        Emit(Unit),
    }
    let mut stack: Vec<_> = groups.into_iter().rev().map(Task::Visit).collect();
    let mut out = Vec::new();
    while let Some(task) = stack.pop() {
        let token = match task {
            Task::Emit(unit) => {
                out.push(unit);
                continue;
            }
            Task::Visit(t) => t,
        };
        if let Some(roots) = orphans.remove(&token) {
            stack.extend(roots.into_iter().rev().map(Task::Visit));
            continue;
        }
        let span = by_token.get(&token)?;
        let mut attachments = children
            .remove(&token)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .peekable();
        for (i, s) in span.slices.iter().enumerate().rev() {
            let (start, text) = match s {
                Slice::Surviving { coord_start, text } => (*coord_start, text.as_slice()),
                Slice::Deleted { .. } => (0, &[][..]),
            };
            for j in (0..=text.len()).rev() {
                while attachments
                    .peek()
                    .is_some_and(|((ord, offset, ..), _)| *ord == i as u32 && *offset == j as u32)
                {
                    stack.extend(attachments.next()?.1.into_iter().rev().map(Task::Visit));
                }
                if j > 0 {
                    stack.push(Task::Emit(Unit {
                        token,
                        coord: start.checked_add((j - 1) as u32)?,
                        value: text[j - 1],
                    }))
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_count_code_units_even_after_replacement() {
        let mut c = Coalescer::default();
        c.splice(0, 0..0, &[0xd83d, 0xde00, 65], None).unwrap();
        c.splice(0, 0..2, &[66], None).unwrap();
        let span = c.spans().remove(0);
        assert!(valid(std::slice::from_ref(&span)));
        assert_eq!(
            span.deltas([1; 16])
                .map(|d| d.coord_start)
                .collect::<Vec<_>>(),
            [3, 2]
        );
        for side in [Side::Before, Side::After] {
            assert_eq!(
                span.resolve(Anchor {
                    span_token: [1; 16],
                    coord: 1,
                    side
                }),
                Some((1, 0))
            );
        }
        assert!(c.splice(0, 0..3, &[], None).is_none());
        assert_eq!(c.spans(), [span]);
    }

    #[test]
    fn before_and_after_siblings_preserve_their_own_commit_order() {
        let make = |v, anchor| {
            let mut c = Coalescer::default();
            c.splice(0, 0..0, &[v], anchor).unwrap();
            c.spans().remove(0)
        };
        let at = |token, side| {
            Some(Anchor {
                span_token: [token; 16],
                coord: 0,
                side,
            })
        };
        let parent = make(3, None);
        let first = make(1, at(3, Side::Before));
        let second = make(2, at(3, Side::Before));
        let last = make(4, at(3, Side::After));
        let nested = make(5, at(4, Side::After));
        let ordered = layout(&[
            ([5; 16], &nested),
            ([1; 16], &first),
            ([2; 16], &second),
            ([3; 16], &parent),
            ([4; 16], &last),
        ])
        .unwrap();
        assert_eq!(
            ordered.iter().map(|u| u.value).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert!(layout(&[([3; 16], &last)]).is_none());
    }
}
