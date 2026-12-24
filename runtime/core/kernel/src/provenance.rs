//! What a session states about the values that it sends with an event.
//!
//! The session knows the labels that came with what it showed. It does not
//! decide who wrote a value or whether a person pressed: the server does.

use crate::Confidentiality;

/// What a session states about one value.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Stated {
    /// The person of the session entered every part of the value.
    pub typed: bool,
    /// The clauses of the labels of everything that the value was made from, as
    /// the session received them.
    pub limits: Confidentiality,
    /// The column of the control's row that the value was copied from
    /// unchanged. The number is one of the plan that drew the control.
    pub from: Option<u32>,
}

impl Stated {
    /// Adds clauses that also limit the value. A clause appears once.
    pub fn limit(&mut self, clauses: &[crate::Clause]) {
        for clause in clauses {
            if !self.limits.contains(clause) {
                self.limits.push(clause.clone());
            }
        }
    }
}
