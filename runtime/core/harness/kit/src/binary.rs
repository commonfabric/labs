//! The driver of the harness's own binary.
//!
//! The binary is the work of later packages. Until one exists, this driver
//! reports each scenario as unsupported and says so, and it is where the
//! package that builds the control protocol writes the client: start the
//! binary with a configuration that names the scripted gateway, connect to
//! its socket, send `session.open` with the profile, `turn.start` with the
//! parts, and read `events.follow` and `export`.
//!
//! The kit is a surface of RUN-26 (HTEST-10), so that package also has this
//! driver make a key for each run, write a configuration that names the kit
//! as a surface with that key, and bind with the key each prompt part for
//! which a scenario states the evidence `kit`. A part that states the role
//! of a direct command and has no evidence is sent unbound. The form of the evidence and of its signature is the records
//! crate's, and the kit defines none. The driver reports each identifier
//! the binary minted, which the control protocol returns, through
//! [`Session::identifiers`], for the comparison of two worlds (HTEST-12).

use std::path::PathBuf;

use crate::{
    driver::{Driver, DriverError, Session, Setup},
    names::NameTable,
};

/// The driver of the harness's own binary.
#[derive(Clone, Debug)]
pub struct Binary {
    /// The binary.
    pub path: PathBuf,
}

impl Driver for Binary {
    fn name(&self) -> &'static str {
        "the harness binary"
    }

    fn names(&self) -> NameTable {
        NameTable::same()
    }

    fn start(&self, _setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        Err(DriverError::Unsupported(format!(
            "running {}: the kit holds no client of the control protocol yet",
            self.path.display()
        )))
    }
}
