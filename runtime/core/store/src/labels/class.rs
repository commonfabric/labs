//! Maps durable class records to the kernel's canonical factored labels.

use std::collections::BTreeMap;

use commonfabric_core_kernel::{
    Atom, Confidentiality, ExchangeUnit, FactoredLabel, KernelFault, Label,
};

/// The three confidentiality components of an exchange unit.
#[derive(Clone, Debug)]
pub struct Exchange {
    pub default_ceiling: Confidentiality,
    pub lower_ceiling: Confidentiality,
    pub release_condition: Confidentiality,
}

impl Exchange {
    /// Returns the components in their durable wire order.
    pub(super) fn components(&self) -> [&Confidentiality; 3] {
        [
            &self.default_ceiling,
            &self.lower_ceiling,
            &self.release_condition,
        ]
    }
}

/// A kernel class and the wire inputs needed to rebuild its opaque factors.
pub(super) struct Class {
    pub label: FactoredLabel,
    pub exchanges: Vec<Exchange>,
    pub needs_expiry_binding: bool,
}

impl Class {
    /// Builds the stored shape with expiry slots in place of absolute deadlines.
    pub fn new(plain: Label, exchanges: Vec<Exchange>) -> Result<Self, KernelFault> {
        let plain = Label {
            confidentiality: bind_clauses(plain.confidentiality, 0),
            integrity: plain.integrity,
        };
        let mut factors = BTreeMap::new();
        for exchange in exchanges {
            let [default_ceiling, lower_ceiling, release_condition] = [
                exchange.default_ceiling,
                exchange.lower_ceiling,
                exchange.release_condition,
            ]
            .map(|clauses| {
                FactoredLabel::try_from(Label {
                    confidentiality: bind_clauses(clauses, 0),
                    integrity: Vec::new(),
                })
                .map(|label| label.confidentiality().to_vec())
            });
            let exchange = Exchange {
                default_ceiling: default_ceiling?,
                lower_ceiling: lower_ceiling?,
                release_condition: release_condition?,
            };
            let unit = ExchangeUnit::new(
                exchange.default_ceiling.clone(),
                exchange.lower_ceiling.clone(),
                exchange.release_condition.clone(),
            )?;
            factors.insert(unit, exchange);
        }
        let (units, exchanges): (Vec<_>, Vec<_>) = factors.into_iter().unzip();
        let label = FactoredLabel::new(plain, units)?;
        let needs_expiry_binding = label
            .confidentiality()
            .iter()
            .chain(exchanges.iter().flat_map(Exchange::components).flatten())
            .flatten()
            .any(|atom| matches!(atom, Atom::Expires(_)));
        Ok(Self {
            label,
            exchanges,
            needs_expiry_binding,
        })
    }

    /// Rebinds every expiry slot to the expiry stored with a row.
    pub fn bind_expiry(&self, deadline: u64) -> Result<FactoredLabel, KernelFault> {
        let units = self
            .exchanges
            .iter()
            .map(|exchange| {
                let [default_ceiling, lower_ceiling, release_condition] = exchange
                    .components()
                    .map(|clauses| bind_clauses(clauses.clone(), deadline));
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
