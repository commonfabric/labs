//! Gives the plans of one source the same indexes on a list they share.
//!
//! The patterns of a source keep their rows in the same tables, and a table has
//! one set of indexes. Each plan declares what its own reads need. A plan that
//! lacked an index of another could not give a row its class in that index
//! (STORE-73), and the store would refuse the plan's table.

use super::*;
use crate::limits::Budget;

/// The number of each index that one plan has to rename.
type Renames = Map<(RelationId, SearchIndexId), SearchIndexId>;

/// Adds to each plan the ordered indexes that the others declare on a relation
/// they share. `plans` begins with the plan of the entry.
///
/// The number of an index is part of its name in the store, so another number
/// makes each space build the index again. An index keeps its number except
/// where the number stands for another definition in an earlier plan or for a
/// search in any plan, and where an earlier plan gives another number to the
/// same definition.
///
/// The indexes of searches stay in the plan that declares them, under the
/// number that the lock has for the call. The store keeps them apart from the
/// table, by their site.
pub(super) fn share(
    plans: &mut [&mut ExecutablePlan],
    file: &str,
    budget: &mut Budget,
) -> Result<()> {
    let mut relations = Map::<RelationId, usize>::new();
    for id in plans.iter().flat_map(|plan| plan.relations.keys()) {
        *relations.entry(*id).or_default() += 1;
    }
    relations.retain(|_, plans| *plans > 1);
    let mut renames = vec![Renames::new(); plans.len()];
    for relation in relations.into_keys() {
        let tables = || {
            plans
                .iter()
                .enumerate()
                .filter_map(|(plan, p)| Some((plan, &p.relations.get(&relation)?.indexes)))
        };
        let mut taken: Set<SearchIndexId> = tables()
            .flat_map(|(_, table)| table.keys().copied())
            .collect();
        budget.charge(file, 8 * (plans.len() + taken.len()))?;
        let mut used: Set<SearchIndexId> = tables()
            .flat_map(|(_, table)| table)
            .filter(|(_, index)| !matches!(index, IndexDef::Ordered { .. }))
            .map(|(&id, _)| id)
            .collect();
        let mut indexes: Vec<(SearchIndexId, IndexDef)> = vec![];
        for (plan, table) in tables() {
            for (&id, index) in table {
                if !matches!(index, IndexDef::Ordered { .. }) {
                    continue;
                }
                budget.charge(file, 8 * (1 + indexes.len()))?;
                let same = indexes.iter().find(|(_, known)| known == index);
                let number = match same {
                    Some((number, _)) => *number,
                    None => {
                        let mut number = id;
                        if !used.insert(number) {
                            while !taken.insert(number) {
                                number.0 = number.0.wrapping_add(1);
                            }
                            used.insert(number);
                        }
                        indexes.push((number, index.clone()));
                        number
                    }
                };
                if number != id {
                    renames[plan].insert((relation, id), number);
                }
            }
        }
        budget.charge(file, 8 * plans.len() * indexes.len())?;
        for plan in plans.iter_mut() {
            if let Some(def) = plan.relations.get_mut(&relation) {
                def.indexes
                    .retain(|_, index| !matches!(index, IndexDef::Ordered { .. }));
                def.indexes.extend(indexes.iter().cloned());
            }
        }
    }
    for (plan, renames) in plans.iter_mut().zip(&renames) {
        if !renames.is_empty() {
            rename(plan, renames, file, budget)?;
        }
    }
    Ok(())
}

/// Names the ordered indexes by their new numbers where the plan reads them:
/// the queries of its views, and the lookups in its functions.
fn rename(
    plan: &mut ExecutablePlan,
    renames: &Renames,
    file: &str,
    budget: &mut Budget,
) -> Result<()> {
    let number = |relation: RelationId, index: &mut SearchIndexId| {
        if let Some(new) = renames.get(&(relation, *index)) {
            *index = *new;
        }
    };
    for read in plan.interface.index_reads.values_mut() {
        number(read.relation, &mut read.index);
    }
    let mut blocks: Vec<&mut Block> = plan.functions.iter_mut().map(|f| &mut f.body).collect();
    while let Some(block) = blocks.pop() {
        budget.charge(file, 1 + block.instructions.len())?;
        for instruction in &mut block.instructions {
            match &mut instruction.operation {
                Operation::RowSeek {
                    relation, index, ..
                } => number(*relation, index),
                Operation::Block { arm } => blocks.push(&mut arm.body),
                Operation::If { yes, no, .. } => blocks.extend([&mut yes.body, &mut no.body]),
                Operation::Loop { body, .. } => blocks.push(body),
                Operation::Switch { arms, default, .. } => blocks.extend(
                    arms.values_mut()
                        .chain(default.iter_mut().map(Box::as_mut))
                        .map(|arm| &mut arm.body),
                ),
                _ => {}
            }
        }
    }
    Ok(())
}
