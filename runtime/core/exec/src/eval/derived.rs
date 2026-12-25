//! Exact threshold evaluation of grouped counts and fixed-scale sums.

use crate::Refusal;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{Snapshot, aggregate::Part},
    schema::RelationKey,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

/// The value is a count or a coefficient in the source column's scale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Group {
    pub key: Vec<u8>,
    pub value: i64,
    pub count: i64,
    pub parts: Vec<Part>,
}

impl Group {
    /// Rejoins the surviving confidentiality and integrity records.
    pub fn label(
        &self,
        labels: &mut LabelDictionary,
        mut resolve: impl FnMut(u32, u32) -> Option<TimedLabel>,
    ) -> Result<TimedLabel, Refusal> {
        let mut parts = self.parts.iter();
        let first = parts.next().ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        })?;
        let seed = resolve(first.class, first.integrity).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        parts.try_fold(seed, |label, p| {
            labels
                .join_ids(
                    &label,
                    &resolve(p.class, p.integrity).ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?,
                )
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })
        })
    }
}

/// Reads a descending window over the caller's approved contribution classes.
/// A group is scored exactly on first sight, including its other readable parts.
pub fn top(
    snapshot: &Snapshot<'_>,
    target: RelationKey,
    classes: &[u32],
    limit: usize,
) -> Result<Vec<Group>, Refusal> {
    if limit == 0 {
        return Ok(vec![]);
    }
    if snapshot.aggregate_has_expiries(target).map_err(|_| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Missing
    })? {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        });
    }
    let classes = classes.iter().copied().collect::<BTreeSet<_>>();
    let score = |key: &[u8]| -> Result<Group, Refusal> {
        let mut group = Group {
            key: key.to_vec(),
            value: 0,
            count: 0,
            parts: vec![],
        };
        let mut total = 0i128;
        for &c in &classes {
            for part in snapshot.partials(target, key, c).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })? {
                group.count = group.count.checked_add(part.count).ok_or(Refusal::Limit)?;
                total += i128::from(part.value);
                group.parts.push(part);
            }
        }
        group.value = total.try_into().map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        })?;
        Ok(group)
    };
    let approved = classes.iter().copied().collect::<Vec<_>>();
    let combined = |build| -> Result<Option<Vec<Group>>, Refusal> {
        snapshot
            .combined_groups(target, &approved, limit, build)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?
            .map(|keys| keys.into_iter().map(|key| score(&key)).collect())
            .transpose()
    };
    if let Some(rows) = combined(false)? {
        return Ok(rows);
    }
    let mut budget = limit.saturating_mul(8);
    let mut seen = BTreeSet::new();
    let mut best = BTreeMap::new();
    let mut streams = Vec::new();
    for &class in &classes {
        streams.push((
            class,
            snapshot.next_group(target, class, None).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?,
        ));
    }
    loop {
        if budget == 0 {
            return combined(true)?.ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            });
        }
        budget -= 1;
        let mut bound = 0i128;
        let mut tie = None;
        let mut any = false;
        for (class, head) in &mut streams {
            let Some((n, key)) = head.as_ref() else {
                continue;
            };
            any = true;
            // A missing class contributes zero, even when all its remaining
            // sums are negative. Equality at a positive bound requires every
            // positive stream's leading value and at least its leading key.
            if *n > 0 {
                bound += i128::from(*n);
                tie = Some(tie.map_or_else(|| key.clone(), |old: Vec<u8>| old.max(key.clone())));
            }
            if seen.insert(key.clone()) {
                let group = score(key)?;
                best.insert((Reverse(group.value), key.clone()), group);
                if best.len() > limit {
                    best.pop_last();
                }
            }
            *head = snapshot
                .next_group(target, *class, head.as_ref())
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?;
        }
        if !any {
            break;
        }
        if best.len() == limit
            && let Some(((Reverse(score), key), _)) = best.last_key_value()
            && (i128::from(*score) > bound
                || (i128::from(*score) == bound && tie.as_ref().is_some_and(|k| key <= k)))
        {
            break;
        }
    }
    Ok(best.into_values().collect())
}

use super::indexed::{Source, WindowRead};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{
    binding::aggregate::integer_group,
    image::Row,
    schema::{Index, Value},
};

/// Recognizes a count with an explicit, unique group-key tiebreaker. Other
/// tie orders need an index on the first contributing occurrence.
pub(super) fn count_index(
    plan: &ExecutablePlan,
    relation: RelationId,
    node: &QueryNode,
    order: &[OrderKey],
) -> Option<(SearchIndexId, FieldId)> {
    let Operator::Group {
        key, aggregates, ..
    } = &node.operator
    else {
        return None;
    };
    let (&count, aggregate) = aggregates.first_key_value()?;
    let TypeDef::Row { fields } = &plan.types[node.row_type.0 as usize] else {
        return None;
    };
    let (&group, _) = fields.iter().find(|(id, _)| **id != count)?;
    let field = &commonfabric_core_store::binding::aggregate::projected_field(plan, *key)?;
    let source = &plan.relations[&relation];
    let ty = &source.fields.get(field)?.ty;
    if aggregates.len() != 1
        || aggregate.kind != AggregateKind::Count
        || aggregate.value.is_some()
        || aggregate.predicate.is_some()
        || ty.optional
        || !matches!(plan.types[ty.ty.0 as usize], TypeDef::Int)
        || !matches!(plan.types[fields.get(&count)?.ty.0 as usize], TypeDef::Int)
        || !matches!(order, [
            OrderKey { column: OrderColumn::Field { field: score }, direction: Direction::Descending },
            OrderKey { column: OrderColumn::Field { field: key }, direction: Direction::Ascending }, ..
        ] if *score == count && *key == group)
    {
        return None;
    }
    source.indexes.iter().find_map(|(&id, index)| {
        let IndexDef::Ordered { keys } = index else {
            return None;
        };
        matches!(keys.as_slice(), [
            OrderKey { column: OrderColumn::Field { field: f }, .. },
            OrderKey { column: OrderColumn::InputOrder, direction: Direction::Ascending },
            OrderKey { column: OrderColumn::RowIdentity, direction: Direction::Ascending }
        ] if f == field)
        .then_some((id, *field))
    })
}

pub(super) struct Representatives {
    pub rows: Vec<Row>,
    pub counts: BTreeMap<commonfabric_core_ir::identity::Id, i64>,
}

pub(super) fn representatives(
    snapshot: &Snapshot<'_>,
    source: RelationKey,
    target: RelationKey,
    index: Index,
    classes: &[u32],
    limit: usize,
) -> Result<Representatives, Refusal> {
    let mut rows = vec![];
    let mut counts = BTreeMap::new();
    for group in top(snapshot, target, classes, limit)? {
        let key = integer_group(&group.key).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        })?;
        let mut seek = WindowRead::new(index, 1);
        let prefix = [Some(Value::Int(key))];
        seek.prefix = &prefix;
        let first = seek
            .read(Source::Sqlite(snapshot, source), classes)?
            .pop()
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
        counts.insert(
            commonfabric_core_ir::identity::Id::from_bytes(first.id),
            group.count,
        );
        rows.push(first);
    }
    Ok(Representatives { rows, counts })
}
