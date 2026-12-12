//! Maps durable class records to the kernel's canonical factored labels.

use commonfabric_core_kernel::{
    Atom, Confidentiality, ExchangeUnit, FactoredLabel, KernelFault, Label,
};
use serde::{Deserialize, Serialize};

/// The three confidentiality components of an exchange unit.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Exchange {
    pub default_ceiling: Confidentiality,
    pub lower_ceiling: Confidentiality,
    pub release_condition: Confidentiality,
}

impl From<&ExchangeUnit> for Exchange {
    fn from(unit: &ExchangeUnit) -> Self {
        let [default_ceiling, lower_ceiling, release_condition] =
            unit.components().map(<[_]>::to_vec);
        Self {
            default_ceiling,
            lower_ceiling,
            release_condition,
        }
    }
}

/// Builds a resolved label from the durable representation of its components.
pub(super) fn factored(
    plain: Label,
    exchanges: Vec<Exchange>,
) -> Result<FactoredLabel, KernelFault> {
    let units = exchanges
        .into_iter()
        .map(|exchange| {
            ExchangeUnit::new(
                exchange.default_ceiling,
                exchange.lower_ceiling,
                exchange.release_condition,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    FactoredLabel::new(plain, units)
}

/// Returns the exact deadlines in the label's plain and exchange clauses.
pub(super) fn deadlines(label: &FactoredLabel) -> impl Iterator<Item = u64> + '_ {
    label
        .confidentiality()
        .iter()
        .chain(
            label
                .exchange_units()
                .iter()
                .flat_map(ExchangeUnit::components)
                .flatten(),
        )
        .flatten()
        .filter_map(|atom| match atom {
            Atom::Expires(deadline) => Some(*deadline),
            _ => None,
        })
}

/// A canonical kernel class and whether it needs a time binding for decisions.
pub(super) struct Class {
    pub label: FactoredLabel,
    pub needs_expiry_binding: bool,
}

impl Class {
    /// Builds the stored shape with expiry slots in place of absolute deadlines.
    pub fn from_label(label: &FactoredLabel) -> Self {
        let label = label.class_shape();
        let needs_expiry_binding = deadlines(&label).next().is_some();
        Self {
            label,
            needs_expiry_binding,
        }
    }

    /// Rebinds every expiry slot to the expiry stored with a row.
    pub fn bind_expiry(&self, deadline: u64) -> Result<FactoredLabel, KernelFault> {
        let units = self
            .label
            .exchange_units()
            .iter()
            .map(|exchange| {
                let [default_ceiling, lower_ceiling, release_condition] = exchange
                    .components()
                    .map(|clauses| bind_clauses(clauses.to_vec(), deadline));
                ExchangeUnit::new(default_ceiling, lower_ceiling, release_condition)
            })
            .collect::<Result<Vec<_>, _>>()?;
        FactoredLabel::new(
            Label {
                confidentiality: bind_clauses(self.label.confidentiality().to_vec(), deadline),
                integrity: self.label.integrity().to_vec(),
            },
            units,
        )
    }
}

/// Maps expiry slots to the wire marker zero or to an absolute deadline.
fn bind_clauses(mut clauses: Confidentiality, time: u64) -> Confidentiality {
    for atom in clauses.iter_mut().flatten() {
        if let Atom::Expires(deadline) = atom {
            *deadline = time;
        }
    }
    clauses
}
