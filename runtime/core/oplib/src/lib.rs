//! Pure compiled-row operations and their explicit fuel charges.

#![forbid(unsafe_code)]

/// Selects the startup representation only for a browser-only build.
/// Cargo unifies the features of every consumer of the operation library.
#[cfg(all(feature = "browser", not(feature = "server")))]
#[macro_export]
macro_rules! select_build {
    (browser { $($browser:item)* } full { $($full:item)* }) => { $($browser)* };
}

/// Selects the full representation for tooling and shared builds.
#[cfg(any(not(feature = "browser"), feature = "server"))]
#[macro_export]
macro_rules! select_build {
    (browser { $($browser:item)* } full { $($full:item)* }) => { $($full)* };
}

mod bytes;
pub mod casing;
pub mod collections;
#[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
mod compact;
#[cfg(feature = "mail")]
mod mail;
#[cfg(not(feature = "mail"))]
mod mail {
    use crate::{
        Fuel,
        collections::{Data, Error},
    };

    /// The browser build has no mail reader. The compiler allows the operation
    /// only in a handler, and the browser does not predict that handler.
    pub(crate) fn parse(_: Vec<Data>, _: &mut Fuel) -> Result<Data, Error> {
        Err(Error::UnknownOperation)
    }
}
#[cfg(feature = "html")]
mod html;
#[cfg(feature = "html")]
mod markdown;
#[cfg(not(feature = "html"))]
mod markdown {
    use crate::{Fuel, collections::Error, text::Text};

    /// The browser build has no converter. The compiler allows the operation
    /// only in a handler, and the browser does not predict that handler.
    pub(crate) fn from_html(_: &Text, _: &mut Fuel) -> Result<Text, Error> {
        Err(Error::UnknownOperation)
    }
}
pub mod numeric;
pub mod profile;
#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
pub mod search;
#[path = "search/types.rs"]
mod search_types;

#[cfg(not(all(feature = "search", any(not(feature = "browser"), feature = "server"))))]
pub mod search {
    pub use super::search_types::*;
    use super::{Fault, Fuel, text::Text};

    /// Whether this build consumes materialized text documents.
    pub const LOCAL_SCAN: bool = false;

    /// Refuses a local scan. Confirmed windows supply the results (SEARCH-35).
    pub fn search_text(
        _rows: &[Vec<Text>],
        _query: &Text,
        _options: &Options,
        _fuel: &mut Fuel,
    ) -> Result<Vec<Hit>, Fault> {
        Err(Fault::Range)
    }
}

pub mod text;
pub mod time_zone;
#[cfg(all(feature = "search", any(not(feature = "browser"), feature = "server")))]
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
pub struct Fuel {
    remaining: u64,
    exhausted: bool,
}

impl Fuel {
    /// Starts an execution with the given budget.
    pub fn new(units: u64) -> Self {
        Self {
            remaining: units,
            exhausted: false,
        }
    }

    /// A failed charge distinguishes exhaustion from spending exactly the allowance.
    pub fn exhausted(&self) -> bool {
        self.exhausted
    }

    /// Returns the unspent work budget.
    pub fn remaining(&self) -> u64 {
        self.remaining
    }

    /// Reserves fuel for an operation before it runs.
    pub fn charge(&mut self, units: u64) -> Result<(), Fault> {
        match self.remaining.checked_sub(units) {
            Some(remaining) => {
                self.remaining = remaining;
                Ok(())
            }
            None => {
                self.remaining = 0;
                self.exhausted = true;
                Err(Fault::Fuel)
            }
        }
    }
}

#[cfg(test)]
mod tests;
