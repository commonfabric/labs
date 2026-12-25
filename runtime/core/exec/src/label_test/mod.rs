//! Integrity requirements on reads and narrowly scoped installation evidence.

use commonfabric_core_ir::plan::RowSetMode;
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};

use crate::{
    Datum, Refusal, RowKey,
    availability::{self, Outcome, Reason, Unavailable},
    cfc,
};

#[cfg(not(target_arch = "wasm32"))]
mod gesture;
#[cfg(not(target_arch = "wasm32"))]
pub use gesture::*;

/// The authenticated viewer and the resolved integrity requirement at this site.
pub struct Required<'a> {
    pub viewer: &'a Clearance,
    pub floor: &'a Clearance,
    pub labels: &'a mut LabelDictionary,
}

fn refused(label: &TimedLabel) -> Unavailable {
    Unavailable {
        label: label.clone(),
        reason: Reason::Refused,
    }
}

// RULING-PENDING(LABEL-92) RULING-PENDING(LABEL-93).
// The kernel owns the comparison.
impl Required<'_> {
    pub fn read(&mut self, value: &Datum) -> Outcome<Datum> {
        if cfc::readable(value, self.viewer, self.labels) != Ok(true)
            || self.labels.satisfies_integrity_id(self.floor, &value.label) != Ok(true)
        {
            return Err(refused(&value.label));
        }
        let mut fuel = 65_536;
        if let Some(reason) = availability::nested(value, self.labels, &mut fuel, 0)
            .map_err(|_| refused(&value.label))?
        {
            return Err(reason);
        }
        Ok(value.clone())
    }

    /// Checks every argument before entering the handler or opening its writes.
    pub fn handler<T>(&mut self, inputs: &[Datum], run: impl FnOnce(&[Datum]) -> T) -> Outcome<T> {
        for input in inputs {
            self.read(input)?;
        }
        Ok(run(inputs))
    }

    pub fn derive(
        &mut self,
        input: &Outcome<Datum>,
        run: impl FnOnce(&Datum) -> Datum,
    ) -> Outcome<Datum> {
        let value = self.read(input.as_ref().map_err(Clone::clone)?)?;
        let mut result = run(&value);
        result.label = self
            .labels
            .join_ids(&value.label, &result.label)
            .map_err(|_| refused(&value.label))?;
        Ok(result)
    }

    /// All tests, including failed ones, influence membership. The audit sink
    /// belongs to the transaction and can refuse the read.
    pub fn rows(
        &mut self,
        mode: RowSetMode,
        existence: &TimedLabel,
        rows: &[Candidate],
        mut audit: impl FnMut(&RowKey) -> Result<(), Refusal>,
    ) -> Outcome<Selection> {
        let mut observed = existence.clone();
        let mut selected = vec![];
        for row in rows {
            let mut stack = vec![&row.field];
            while let Some(value) = stack.pop() {
                observed = self
                    .labels
                    .join_ids(&observed, &value.label)
                    .map_err(|_| refused(&observed))?;
                stack.extend(value.children());
            }
            match self.read(&row.field) {
                Ok(_) => selected.push(row.key.clone()),
                Err(reason) if reason.reason != Reason::Refused => {
                    return Err(Unavailable {
                        label: observed,
                        reason: reason.reason,
                    });
                }
                Err(_) if mode == RowSetMode::Skip && row.allow_skip => {
                    audit(&row.key).map_err(|_| refused(&observed))?
                }
                Err(_) => return Err(refused(&observed)),
            }
        }
        Ok(Selection {
            existence: observed,
            rows: selected,
        })
    }
}

pub struct Candidate {
    pub key: RowKey,
    pub field: Datum,
    pub allow_skip: bool,
}

/// Every returned row and the count share this existence label.
#[derive(Debug, Eq, PartialEq)]
pub struct Selection {
    pub existence: TimedLabel,
    pub rows: Vec<RowKey>,
}

impl Selection {
    pub fn deliver(
        self,
        viewer: &Clearance,
        labels: &mut LabelDictionary,
    ) -> Result<Vec<RowKey>, Refusal> {
        if labels.can_access_id(viewer, &self.existence) != Ok(true) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        Ok(self.rows)
    }
}
