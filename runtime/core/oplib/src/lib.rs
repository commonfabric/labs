//! Pure compiled-row operations and their explicit fuel charges.

#![forbid(unsafe_code)]

pub mod collections;
pub mod numeric;
pub mod profile;
pub mod search;
pub mod text;
pub mod tokenize;
pub mod value;
pub mod vector;

#[cfg(feature = "text")]
pub use collections::validate_regexp;

/// An operation failed before producing a value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Fuel,
    Range,
    Syntax,
}

/// The remaining work budget for a single execution.
pub struct Fuel(u64);

impl Fuel {
    /// Starts an execution with the given budget.
    pub fn new(units: u64) -> Self {
        Self(units)
    }

    /// Returns the unspent work budget.
    pub fn remaining(&self) -> u64 {
        self.0
    }

    /// Reserves fuel for an operation before it runs.
    pub fn charge(&mut self, units: u64) -> Result<(), Fault> {
        match self.0.checked_sub(units) {
            Some(remaining) => {
                self.0 = remaining;
                Ok(())
            }
            None => {
                self.0 = 0;
                Err(Fault::Fuel)
            }
        }
    }
}

#[cfg(test)]
mod tests;
