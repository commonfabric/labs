//! Incremental forms for row-local transformations and indexed joins.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::identity::{
    Cause, Derivation, Id, IdentityKey, SiteId, SpaceIdentity, mint,
};

use crate::Refusal;

/// A row with its canonical identity. Its value carries its order and labels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Element<T> {
    pub id: Id,
    pub value: T,
}

/// One combined transition across the batch's old and new snapshots.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change<T> {
    pub before: Option<T>,
    pub after: Option<T>,
}

impl<T> Default for Change<T> {
    fn default() -> Self {
        Self {
            before: None,
            after: None,
        }
    }
}

impl<T> Change<T> {
    fn at(&self, image: Image) -> Option<&T> {
        match image {
            Image::Before => self.before.as_ref(),
            Image::After => self.after.as_ref(),
        }
    }

    fn set(&mut self, image: Image, value: T) -> Result<(), Refusal> {
        let slot = match image {
            Image::Before => &mut self.before,
            Image::After => &mut self.after,
        };
        if slot.is_some() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        *slot = Some(value);
        Ok(())
    }

    /// Transforms each present side independently, with its snapshot.
    pub fn try_map<U>(
        &self,
        mut project: impl FnMut(Image, &T) -> Result<Option<U>, Refusal>,
    ) -> Result<Change<U>, Refusal> {
        let mut result = Change::default();
        for image in IMAGES {
            if let Some(row) = self.at(image)
                && let Some(output) = project(image, row)?
            {
                result.set(image, output)?;
            }
        }
        Ok(result)
    }
}

/// Which source image a projection or index probe must use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Image {
    Before,
    After,
}

const IMAGES: [Image; 2] = [Image::Before, Image::After];

/// Filters one transition. The predicate returns the surviving row with
/// the existence label of its predicate decision.
pub fn filter<T>(
    change: &Change<Element<T>>,
    mut predicate: impl FnMut(Image, &T) -> Result<Option<T>, Refusal>,
) -> Result<Change<Element<T>>, Refusal> {
    change.try_map(|image, row| {
        Ok(predicate(image, &row.value)?.map(|value| Element { id: row.id, value }))
    })
}

/// Maps one transition while retaining the row's identity.
pub fn map<T, U>(
    change: &Change<Element<T>>,
    mut project: impl FnMut(Image, &T) -> Result<U, Refusal>,
) -> Result<Change<Element<U>>, Refusal> {
    change.try_map(|image, row| {
        Ok(Some(Element {
            id: row.id,
            value: project(image, &row.value)?,
        }))
    })
}

/// Mints the recomputing evaluator's one-to-many element identity.
pub fn sub_key(space: &SpaceIdentity, site: SiteId, input: Id, key: IdentityKey<'_>) -> Id {
    mint(
        space,
        &Cause::Derived {
            site,
            from: Derivation::SubKey { input, key },
        },
    )
}

/// Expands just the changed input row and pairs its elements by sub-key.
pub fn flat_map<T, U>(
    change: &Change<Element<T>>,
    space: &SpaceIdentity,
    site: SiteId,
    mut expand: impl FnMut(Image, &T) -> Result<Vec<U>, Refusal>,
    mut key: impl for<'a> FnMut(&'a U) -> Result<IdentityKey<'a>, Refusal>,
) -> Result<Vec<Change<Element<U>>>, Refusal> {
    let mut output = BTreeMap::<_, Change<_>>::new();
    for image in IMAGES {
        if let Some(row) = change.at(image) {
            for value in expand(image, &row.value)? {
                let id = sub_key(space, site, row.id, key(&value)?);
                output
                    .entry(id)
                    .or_default()
                    .set(image, Element { id, value })?;
            }
        }
    }
    Ok(output.into_values().collect())
}

/// One union occurrence, in branch order and then in the branch's order.
/// The branch distinguishes occurrences of the same identity in the union.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnionElement<T> {
    pub branch: usize,
    pub element: Element<T>,
}

/// Stores occurrences by incoming identity. A change in one branch can
/// promote or demote an unchanged occurrence in a different branch.
pub struct Union<T>(BTreeMap<Id, BTreeMap<usize, T>>);

impl<T> Default for Union<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: Clone + PartialEq> Union<T> {
    /// Applies a batch atomically, pairing transitions by output identity.
    /// The order key is the branch followed by the order carried by T.
    pub fn update(
        &mut self,
        space: &SpaceIdentity,
        node: usize,
        branches: impl IntoIterator<Item = (usize, Vec<Change<Element<T>>>)>,
    ) -> Result<Vec<Change<UnionElement<T>>>, Refusal> {
        let mut edits = BTreeMap::<Id, BTreeMap<usize, Change<T>>>::new();
        for (branch, changes) in branches {
            for change in changes {
                for (image, item) in [(Image::Before, change.before), (Image::After, change.after)]
                {
                    if let Some(row) = item {
                        edits
                            .entry(row.id)
                            .or_default()
                            .entry(branch)
                            .or_default()
                            .set(image, row.value)?;
                    }
                }
            }
        }
        let mut output = BTreeMap::<Id, Change<_>>::new();
        let mut staged = Vec::new();
        for (input, changes) in edits {
            let mut occurrences = self.0.get(&input).cloned().unwrap_or_default();
            let mut record = |image, rows: &BTreeMap<usize, T>| -> Result<(), Refusal> {
                for (index, (&branch, value)) in rows.iter().enumerate() {
                    let id = if index == 0 {
                        input
                    } else {
                        commonfabric_core_ir::identity::union_duplicate(space, node, input, branch)
                    };
                    output.entry(id).or_default().set(
                        image,
                        UnionElement {
                            branch,
                            element: Element {
                                id,
                                value: value.clone(),
                            },
                        },
                    )?;
                }
                Ok(())
            };
            record(Image::Before, &occurrences)?;
            for (branch, change) in changes {
                if occurrences.remove(&branch) != change.before {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::InvalidInput
                    });
                }
                if let Some(value) = change.after {
                    occurrences.insert(branch, value);
                }
            }
            record(Image::After, &occurrences)?;
            staged.push((input, occurrences));
        }
        for (input, occurrences) in staged {
            if occurrences.is_empty() {
                self.0.remove(&input);
            } else {
                self.0.insert(input, occurrences);
            }
        }
        let mut changes: Vec<_> = output
            .into_values()
            .filter(|change| change.before != change.after)
            .collect();
        changes.sort_by_key(|c| c.after.as_ref().or(c.before.as_ref()).unwrap().branch);
        Ok(changes)
    }
}

/// Probes the existing opposite-side equality index in either source image.
pub trait JoinIndex {
    type Left;
    type Right;

    fn matching_right(
        &mut self,
        image: Image,
        left: &Self::Left,
    ) -> Result<Vec<Element<Self::Right>>, Refusal>;

    fn matching_left(
        &mut self,
        image: Image,
        right: &Self::Right,
    ) -> Result<Vec<Element<Self::Left>>, Refusal>;
}

/// Mints the recomputing evaluator's identity for a matched pair.
pub fn join_key(space: &SpaceIdentity, site: SiteId, left: Id, right: Id) -> Id {
    mint(
        space,
        &Cause::Derived {
            site,
            from: Derivation::Join {
                left,
                right: Some(right),
            },
        },
    )
}

/// Computes an inner join's delta with one opposite-side probe per changed
/// input image. A pair with both sides changed is projected once per image.
pub fn inner_join<I: JoinIndex, U>(
    left: &[Change<Element<I::Left>>],
    right: &[Change<Element<I::Right>>],
    indexes: &mut I,
    space: &SpaceIdentity,
    site: SiteId,
    mut project: impl FnMut(Image, &I::Left, &I::Right) -> Result<U, Refusal>,
) -> Result<Vec<Change<Element<U>>>, Refusal> {
    let mut output = BTreeMap::<_, Change<_>>::new();
    for image in IMAGES {
        let mut emit = |left: &Element<I::Left>, right: &Element<I::Right>| {
            let id = join_key(space, site, left.id, right.id);
            let value = project(image, &left.value, &right.value)?;
            output
                .entry(id)
                .or_default()
                .set(image, Element { id, value })
        };
        let mut changed_left = BTreeSet::new();
        for row in left.iter().filter_map(|change| change.at(image)) {
            if !changed_left.insert(row.id) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            }
            for other in indexes.matching_right(image, &row.value)? {
                emit(row, &other)?;
            }
        }
        for row in right.iter().filter_map(|change| change.at(image)) {
            for other in indexes.matching_left(image, &row.value)? {
                if !changed_left.contains(&other.id) {
                    emit(&other, row)?;
                }
            }
        }
    }
    Ok(output.into_values().collect())
}

/// Access paths for a row reference and its inverse. The point probe resolves
/// the reference and supplies any transactional absence or tombstone label.
pub trait LookupIndex {
    type Source;
    type Target;

    fn referencing(&mut self, image: Image, target: Id) -> Result<Vec<Id>, Refusal>;
    fn source(&mut self, image: Image, source: Id) -> Result<Option<Self::Source>, Refusal>;
    fn target(&mut self, image: Image, source: &Self::Source) -> Result<Self::Target, Refusal>;
}

/// Re-evaluates only sources changed directly or found through the inverse
/// reference index. A missing target is represented by the point probe.
pub fn lookup<I: LookupIndex, U>(
    sources: &[Id],
    targets: &[Id],
    indexes: &mut I,
    mut project: impl FnMut(Image, &I::Source, I::Target) -> Result<U, Refusal>,
) -> Result<Vec<Change<Element<U>>>, Refusal> {
    let mut inputs = sources.iter().copied().collect::<BTreeSet<_>>();
    for &target in targets {
        for image in IMAGES {
            inputs.extend(indexes.referencing(image, target)?);
        }
    }
    inputs
        .into_iter()
        .map(|id| {
            let mut change = Change::default();
            for image in IMAGES {
                if let Some(source) = indexes.source(image, id)? {
                    let target = indexes.target(image, &source)?;
                    let value = project(image, &source, target)?;
                    change.set(image, Element { id, value })?;
                }
            }
            Ok(change)
        })
        .collect()
}

#[cfg(test)]
mod tests;
