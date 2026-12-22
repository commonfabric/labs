//! Reduces a failing case.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::*;

use crate::{
    builder,
    case::Case,
    choices::Choices,
    state::{Cell, Data, State, Target},
};

/// Removes what a failure does not need.
///
/// Every step keeps the plan verified and the two states alike for the
/// viewer. `fails` decides whether the smaller case still shows the failure.
pub fn reduce(case: &mut Case, mut fails: impl FnMut(&mut Case) -> bool) {
    loop {
        let mut changed = false;
        for id in case.schema.reachable() {
            if id == case.schema.compare || id == case.schema.compare_by {
                continue;
            }
            let function = id.0 as usize;
            let mut index = 0;
            while index < count(&case.schema.plan.functions[function].body) {
                let removed = [None, Some(true), Some(false)]
                    .into_iter()
                    .any(|constant| instruction(case, function, index, constant, &mut fails));
                changed |= removed;
                index += 1;
            }
        }
        changed |= states(case, &mut fails);
        if !changed {
            return;
        }
    }
}

fn arms(operation: &mut Operation) -> Vec<&mut Block> {
    match operation {
        Operation::Block { arm } => vec![&mut arm.body],
        Operation::If { yes, no, .. } => vec![&mut yes.body, &mut no.body],
        Operation::Loop { body, .. } => vec![body],
        Operation::Switch { arms, default, .. } => arms
            .values_mut()
            .chain(default.as_deref_mut())
            .map(|arm| &mut arm.body)
            .collect(),
        _ => vec![],
    }
}

fn count(block: &Block) -> usize {
    let mut total = 0;
    each(&mut block.clone(), &mut |_, _| {
        total += 1;
        false
    });
    total
}

/// Visits instructions in order until `visit` returns true.
fn each(block: &mut Block, visit: &mut impl FnMut(&mut Vec<Instruction>, usize) -> bool) -> bool {
    let mut index = 0;
    while index < block.instructions.len() {
        if visit(&mut block.instructions, index) {
            return true;
        }
        for inner in arms(&mut block.instructions[index].operation) {
            if each(inner, visit) {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// Tries one replacement of the instruction at a position.
///
/// An instruction without a result is removed. Any other becomes a constant,
/// which keeps later value numbers. An unused result can be `Unit`.
fn instruction(
    case: &mut Case,
    function: usize,
    position: usize,
    constant: Option<bool>,
    fails: &mut impl FnMut(&mut Case) -> bool,
) -> bool {
    let plan = &mut case.schema.plan;
    let before = plan.functions[function].body.clone();
    let mut constants = plan.constants.clone();
    let mut remaining = position;
    let mut edited = false;
    let (types, unit) = (&plan.types, case.schema.types.unit);
    each(&mut plan.functions[function].body, &mut |list, index| {
        if remaining > 0 {
            remaining -= 1;
            return false;
        }
        match (constant, list[index].result) {
            (None, None) => {
                list.remove(index);
                edited = true;
            }
            (Some(unused), Some(ty)) => {
                let ty = if unused { unit } else { ty };
                let simple = match &types[ty.0 as usize] {
                    TypeDef::Unit => Some(Literal::Unit),
                    TypeDef::Int => Some(Literal::Int { value: 0 }),
                    TypeDef::Bool => Some(Literal::Bool { value: false }),
                    _ => builder::literal(&mut Choices::seeded(0), types, ty),
                };
                if let Some(value) = simple
                    && (!matches!(list[index].operation, Operation::Constant { .. })
                        || unused && list[index].result != Some(unit))
                {
                    constants.push(Constant::Value { ty, value });
                    list[index] = Instruction {
                        result: Some(ty),
                        operation: Operation::Constant {
                            constant: ConstantId(constants.len() as u32 - 1),
                        },
                    };
                    edited = true;
                }
            }
            _ => {}
        }
        true
    });
    if !edited {
        return false;
    }
    let constants = std::mem::replace(&mut plan.constants, constants);
    if case.schema.verify().is_ok() && fails(case) {
        return true;
    }
    case.schema.plan.constants = constants;
    case.schema.plan.functions[function].body = before;
    false
}

fn states(case: &mut Case, fails: &mut impl FnMut(&mut Case) -> bool) -> bool {
    let mut changed = false;
    let mut attempt = |case: &mut Case, edit: &mut dyn FnMut(&mut State, &mut State)| {
        let before = (case.pair.left.clone(), case.pair.right.clone());
        edit(&mut case.pair.left, &mut case.pair.right);
        if before == (case.pair.left.clone(), case.pair.right.clone()) {
            return;
        }
        if fails(case) {
            changed = true;
        } else {
            (case.pair.left, case.pair.right) = before;
        }
    };
    let rows: BTreeSet<_> = case
        .pair
        .left
        .rows
        .keys()
        .chain(case.pair.right.rows.keys())
        .chain(case.pair.left.tombstones.keys())
        .chain(case.pair.right.tombstones.keys())
        .copied()
        .collect();
    for key in rows {
        attempt(case, &mut |left, right| {
            for state in [left, right] {
                state.rows.remove(&key);
                state.tombstones.remove(&key);
            }
        });
        attempt(case, &mut |left, right| {
            copy(&left.rows, &mut right.rows, key);
            copy(&left.tombstones, &mut right.tombstones, key);
        });
        attempt(case, &mut |left, right| {
            for state in [left, right] {
                if let Some(row) = state.rows.get_mut(&key) {
                    row.order = None;
                }
            }
        });
        let fields: BTreeSet<_> = [&case.pair.left, &case.pair.right]
            .into_iter()
            .filter_map(|state| state.rows.get(&key))
            .flat_map(|row| row.fields.keys().copied())
            .collect();
        for field in fields {
            attempt(case, &mut |left, right| {
                if let (Some(left), Some(right)) = (left.rows.get(&key), right.rows.get_mut(&key)) {
                    copy(&left.fields, &mut right.fields, field);
                }
            });
            // Only a relation whose bound is hidden has a field in one state
            // and not in the other. That bound also covers the field.
            attempt(case, &mut |left, right| {
                let cells: Vec<_> = [left, right]
                    .into_iter()
                    .filter_map(|state| state.rows.get_mut(&key)?.fields.get_mut(&field))
                    .collect();
                if cells.windows(2).all(|pair| pair[0] == pair[1]) {
                    cells.into_iter().for_each(publish);
                }
            });
        }
    }
    for index in 0..=case.pair.left.arguments.len() {
        attempt(case, &mut |left, right| {
            *input(right, index) = input(left, index).clone();
        });
        attempt(case, &mut |left, right| {
            let (left, right) = (input(left, index), input(right, index));
            if left == right {
                publish(left);
                publish(right);
            }
        });
    }
    let answers: Vec<_> = case.pair.left.answers.keys().copied().collect();
    for read in answers {
        attempt(case, &mut |left, right| {
            right.answers.insert(read, left.answers[&read].clone());
        });
    }
    // Labels both states share. The bounds stay, because the states differ
    // only in rows that those hide.
    for field in case.pair.catalog.fields.clone().into_keys() {
        let label = case.pair.catalog.fields.insert(field, 0);
        if label == Some(0) || !fails(case) {
            case.pair
                .catalog
                .fields
                .extend(label.map(|label| (field, label)));
        } else {
            changed = true;
        }
    }
    let targets: Vec<Target> = case.pair.catalog.ceilings.keys().copied().collect();
    for target in targets {
        let mut ceiling = case.pair.catalog.ceilings[&target].clone();
        if ceiling.label == 1 && ceiling.integrity.is_none() {
            continue;
        }
        (ceiling.label, ceiling.integrity) = (1, None);
        let before = case.pair.catalog.ceilings.insert(target, ceiling);
        if !fails(case) {
            case.pair
                .catalog
                .ceilings
                .extend(before.map(|ceiling| (target, ceiling)));
        } else {
            changed = true;
        }
    }
    changed
}

/// Makes an entry the same in `to` as in `from`, where it can be absent.
fn copy<K: Ord, V: Clone>(from: &BTreeMap<K, V>, to: &mut BTreeMap<K, V>, key: K) {
    match from.get(&key) {
        Some(value) => {
            to.insert(key, value.clone());
        }
        None => {
            to.remove(&key);
        }
    }
}

/// Returns an argument, or the owner for the index after the last argument.
fn input(state: &mut State, index: usize) -> &mut Cell {
    state.arguments.get_mut(index).unwrap_or(&mut state.owner)
}

/// Labels a value and everything below it public.
fn publish(cell: &mut Cell) {
    cell.label = 0;
    match &mut cell.data {
        Data::Some(inner) | Data::Union(_, inner) => publish(inner),
        Data::Record(cells) => cells.values_mut().for_each(publish),
        Data::Array(cells) => cells.iter_mut().for_each(publish),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use commonfabric_core_ir::identity::Id;

    use super::*;
    use crate::{
        render,
        schema::{COUNT, ITEMS},
        state::{StoredRow, row_id},
    };

    /// A case with one stored row, which only the right state has.
    fn one_row() -> (Case, (RelationId, Id)) {
        let mut case = Case::seeded(0);
        let key = (ITEMS, row_id(ITEMS, 0));
        for state in [&mut case.pair.left, &mut case.pair.right] {
            state.rows.clear();
            state.tombstones.clear();
        }
        let number = Cell {
            data: Data::Int(7),
            label: 2,
        };
        let row = StoredRow {
            existence: 0,
            fields: [(COUNT, number)].into(),
            order: Some((3, 2)),
        };
        case.pair.right.rows.insert(key, row);
        (case, key)
    }

    #[test]
    fn a_row_in_the_right_state_alone_is_reduced() {
        let (mut case, key) = one_row();
        reduce(&mut case, |case| {
            !case.pair.left.rows.contains_key(&key) && case.pair.right.rows.contains_key(&key)
        });
        let row = &case.pair.right.rows[&key];
        assert_eq!(row.order, None);
        assert_eq!(row.fields[&COUNT].label, 0);
    }

    #[test]
    fn a_public_field_label_lets_the_next_pass_remove_a_row() {
        let (mut case, key) = one_row();
        let field = (ITEMS, COUNT);
        case.pair.catalog.fields.insert(field, 2);
        let labeled = |case: &Case| case.pair.catalog.fields[&field] != 0;
        let stored = |case: &Case| case.pair.right.rows.contains_key(&key);
        // Nothing but the label and the row is left for the second reduction.
        reduce(&mut case, |case| labeled(case) && stored(case));
        reduce(&mut case, |case| !labeled(case) || stored(case));
        assert!(!labeled(&case) && !stored(&case));
    }

    /// A case whose states differ in the owner.
    fn two_owners() -> Case {
        let (mut case, _) = one_row();
        for (state, index) in [(&mut case.pair.left, 0), (&mut case.pair.right, 1)] {
            state.owner = Cell {
                data: Data::Row(ITEMS, row_id(ITEMS, index)),
                label: 2,
            };
        }
        case
    }

    #[test]
    fn a_description_shows_an_owner_that_the_failure_needs() {
        let mut case = two_owners();
        reduce(&mut case, |case| {
            case.pair.left.owner != case.pair.right.owner
        });
        assert!(render::case(&case).contains("\nowner:\n  left "));
    }

    #[test]
    fn an_owner_that_the_failure_does_not_need_is_the_same_and_public() {
        let mut case = two_owners();
        reduce(&mut case, |_| true);
        assert!(case.pair.left.owner == case.pair.right.owner);
        assert_eq!(case.pair.left.owner.label, 0);
    }
}
