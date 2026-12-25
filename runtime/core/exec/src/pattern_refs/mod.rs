//! Dynamic application sites resolve verified plans from interned references.

#[cfg(not(target_arch = "wasm32"))]
mod durable;
#[cfg(not(target_arch = "wasm32"))]
pub use durable::*;

use commonfabric_core_ir::{
    identity::Id,
    plan::{LineageId, PlanHash, SiteId},
};
use std::collections::BTreeMap;

/// State follows the owning row and the pattern lineage across reference swaps.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Owner {
    pub row: Id,
    pub site: SiteId,
    pub pattern: LineageId,
}

/// Groups a projection once per plan and restores the order of its inputs.
pub fn grouped<T, U, E>(
    rows: impl IntoIterator<Item = (PlanHash, T)>,
    mut apply: impl FnMut(PlanHash, Vec<T>) -> Result<Vec<U>, E>,
    mismatch: impl Fn() -> E,
) -> Result<Vec<U>, E> {
    let mut groups = BTreeMap::<_, (Vec<usize>, Vec<T>)>::new();
    let mut output = vec![];
    for (hash, row) in rows {
        let (positions, batch) = groups.entry(hash).or_default();
        positions.push(output.len());
        batch.push(row);
        output.push(None);
    }
    for (hash, (positions, batch)) in groups {
        let results = apply(hash, batch)?;
        if positions.len() != results.len() {
            return Err(mismatch());
        }
        for (index, value) in positions.into_iter().zip(results) {
            output[index] = Some(value);
        }
    }
    output
        .into_iter()
        .map(|v| v.ok_or_else(&mismatch))
        .collect()
}

use crate::{
    Datum, Refusal,
    eval::{OutputRow, QueryBindings, QueryOutput},
};
use commonfabric_core_ir::plan::{FieldUse, InputId, Operator, ParameterId, SubPlanUseId};
use commonfabric_core_kernel::TimedLabel;

/// Adapts the evaluator's dynamic sub-pattern operator to a batched site.
/// The resolver receives each pattern field with its original label.
pub struct RowBindings<F> {
    pub site: SubPlanUseId,
    pub existence: TimedLabel,
    pub apply: F,
}

impl<F> QueryBindings for RowBindings<F>
where
    F: Fn(&[(&OutputRow, &Datum)]) -> Result<Vec<Datum>, Refusal>,
{
    fn input(&self, _: InputId, _: &BTreeMap<ParameterId, Datum>) -> Result<QueryOutput, Refusal> {
        Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })
    }

    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })
    }

    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        let Operator::PerRowRef {
            pattern, sub_plan, ..
        } = operator
        else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        if *sub_plan != self.site {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let input = rows
            .iter()
            .map(|row| Ok((row, row.field(*pattern)?)))
            .collect::<Result<Vec<_>, Refusal>>()?;
        let values = (self.apply)(&input)?;
        if values.len() != rows.len() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        Ok(QueryOutput {
            existence: self.existence.clone(),
            cursors: BTreeMap::new(),
            rows: rows
                .iter()
                .zip(values)
                .map(|(row, record)| OutputRow {
                    id: row.id,
                    record,
                    order: row.order.clone(),
                })
                .collect(),
        })
    }
}
