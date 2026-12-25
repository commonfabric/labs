//! Atoms that a later version adds.

#[cfg(any(feature = "serde", test, not(target_arch = "wasm32")))]
use serde::{Deserialize, Serialize};

use crate::{Atom, FactoredLabel, IntegrityAtom};

/// The most bytes that the name and the content of one unknown atom have together.
pub const UNKNOWN_ATOM_BYTES: usize = 512;

/// The most bytes of unknown atoms that a label from another server may have.
pub const UNKNOWN_LABEL_BYTES: usize = 16 * 1024;

/// The name and the encoded content of an atom, within `UNKNOWN_ATOM_BYTES`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize),
    serde(try_from = "Unchecked")
)]
pub struct UnknownAtom {
    name: String,
    body: Vec<u8>,
}

#[cfg(any(feature = "serde", test, not(target_arch = "wasm32")))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unchecked {
    name: String,
    body: Vec<u8>,
}

#[cfg(any(feature = "serde", test, not(target_arch = "wasm32")))]
impl TryFrom<Unchecked> for UnknownAtom {
    type Error = &'static str;

    fn try_from(atom: Unchecked) -> Result<Self, Self::Error> {
        Self::new(atom.name, atom.body).ok_or("an unknown atom has more than 512 bytes")
    }
}

impl UnknownAtom {
    /// Returns nothing if the atom is longer than the limit.
    pub fn new(name: String, body: Vec<u8>) -> Option<Self> {
        let atom = Self { name, body };
        (atom.bytes() <= UNKNOWN_ATOM_BYTES).then_some(atom)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    fn bytes(&self) -> usize {
        self.name.len().saturating_add(self.body.len())
    }
}

impl FactoredLabel {
    /// How many bytes the unknown atoms in all parts of the label have together.
    pub fn unknown_bytes(&self) -> usize {
        let certified = self.integrity().iter().filter_map(|atom| match atom {
            IntegrityAtom::PolicyCertified { enforcer, .. } => enforcer.as_ref(),
            _ => None,
        });
        self.exchange_units()
            .iter()
            .flat_map(|unit| unit.components())
            .chain([self.confidentiality()])
            .flatten()
            .flatten()
            .chain(certified)
            .map(|atom| match atom {
                Atom::Unknown(atom) => atom.bytes(),
                _ => 0,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExchangeUnit, Label};

    #[test]
    fn an_atom_has_at_most_512_bytes() {
        let atom = |body: usize| UnknownAtom::new("name".into(), vec![7; body]);
        assert!(atom(508).is_some());
        assert!(atom(509).is_none());

        let read = |body: usize| {
            serde_json::from_value::<UnknownAtom>(serde_json::json!({
                "name": "name", "body": vec![7; body],
            }))
        };
        assert_eq!(read(508).ok(), atom(508));
        assert!(read(509).unwrap_err().to_string().contains("512 bytes"));
    }

    #[test]
    fn every_part_of_a_label_counts() {
        let atom = |name: &str| {
            Atom::Unknown(Box::new(UnknownAtom::new(name.into(), vec![1, 2]).unwrap()))
        };
        let plain = Label {
            confidentiality: vec![vec![Atom::User("ada".into()), atom("a")]],
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "p".into(),
                enforcer: Some(atom("b")),
            }],
        };
        let unit = ExchangeUnit::new(
            vec![vec![atom("c")]],
            vec![vec![atom("d")]],
            vec![vec![atom("e")]],
        )
        .unwrap();
        let label = FactoredLabel::new(plain, vec![unit]).unwrap();
        assert_eq!(label.unknown_bytes(), 5 * 3);
    }

    #[test]
    fn a_join_keeps_the_unknown_atoms_of_both_labels() {
        let label = |name: &str| {
            let atom = UnknownAtom::new(name.into(), vec![1]).unwrap();
            FactoredLabel::try_from(Label {
                confidentiality: vec![vec![Atom::Unknown(Box::new(atom))]],
                ..Label::default()
            })
            .unwrap()
        };
        let joined = label("a").join(&label("b"));
        for part in ["a", "b"] {
            let clause = &label(part).confidentiality()[0];
            assert!(joined.confidentiality().contains(clause));
        }
        assert_eq!(joined.confidentiality().len(), 2);
    }
}
