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

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: RelationId = RelationId(1);

    fn ordered(field: u32) -> IndexDef {
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field {
                    field: FieldId(field),
                },
                direction: Direction::Ascending,
            }],
        }
    }

    fn vector() -> IndexDef {
        IndexDef::Vector {
            site: SiteId([1; 32]),
            key: FieldId(9),
            metric: Metric::Cosine,
            filter: None,
        }
    }

    /// A plan with these indexes on a list, whose queries read the ordered ones.
    fn plan(relation: RelationId, indexes: &[(u32, IndexDef)]) -> ExecutablePlan {
        let mut plan = emit::new_plan(LineageId([1; 32]));
        let list = RelationDef {
            row_type: TypeId(0),
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: Map::new(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
            source: RelationSource::Stored,
        };
        let list = plan.relations.entry(relation).or_insert(list);
        for (query, (id, def)) in indexes.iter().enumerate() {
            let index = SearchIndexId(*id);
            list.indexes.insert(index, def.clone());
            if matches!(def, IndexDef::Ordered { .. }) {
                let read = IndexRead { relation, index };
                let query = QueryId(query as u32);
                plan.interface.index_reads.insert(query, read);
            }
        }
        plan
    }

    /// The index that each query reads, in the order of the queries.
    fn read(plan: &ExecutablePlan) -> Vec<IndexDef> {
        let reads = plan.interface.index_reads.values();
        let index = |read: &IndexRead| plan.relations[&read.relation].indexes[&read.index].clone();
        reads.map(index).collect()
    }

    #[test]
    fn every_plan_of_a_shared_list_reads_the_index_that_it_declared() {
        let own = [
            vec![(0, ordered(1)), (4, ordered(2))],
            vec![(0, ordered(2)), (1, ordered(3))],
            vec![(0, ordered(4)), (1, ordered(1)), (2, ordered(3))],
        ];
        let mut plans = own.each_ref().map(|own| plan(LINES, own));
        let mut other = plan(RelationId(2), &own[1]);
        let apart = other.clone();
        let [entry, card, note] = &mut plans;
        let all = &mut [entry, card, note, &mut other];
        share(all, "main.tsx", &mut Budget(1 << 20)).unwrap();

        // A list that one plan has alone keeps its indexes.
        assert_eq!(other, apart);
        let table = &plans[0].relations[&LINES].indexes;
        assert_eq!(table.len(), 4);
        for (id, def) in &own[0] {
            assert_eq!(table[&SearchIndexId(*id)], *def);
        }
        for (plan, own) in plans.iter().zip(&own) {
            assert_eq!(plan.relations[&LINES].indexes, *table);
            let declared: Vec<_> = own.iter().map(|(_, def)| def.clone()).collect();
            assert_eq!(read(plan), declared);
        }
    }

    #[test]
    fn the_index_of_a_search_keeps_its_number_in_its_own_plan() {
        let mut entry = plan(LINES, &[(0, ordered(1)), (7, ordered(2))]);
        let mut card = plan(LINES, &[(0, ordered(3)), (7, vector())]);
        let plans = &mut [&mut entry, &mut card];
        share(plans, "main.tsx", &mut Budget(1 << 20)).unwrap();
        let of = |plan: &ExecutablePlan| plan.relations[&LINES].indexes.clone();
        let (page, mut searched) = (of(&entry), of(&card));
        assert_eq!(searched.remove(&SearchIndexId(7)), Some(vector()));
        assert_eq!(page, searched);
        assert!(!page.contains_key(&SearchIndexId(7)));
        assert_eq!(read(&entry), [ordered(1), ordered(2)]);
        assert_eq!(read(&card), [ordered(3)]);
    }
}
