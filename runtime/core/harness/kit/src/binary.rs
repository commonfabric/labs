//! The driver of the harness's own binary.
//!
//! The binary is the work of later packages. Until one exists, this driver
//! reports each scenario as unsupported and says so. Package H.5, which
//! builds the control protocol, writes the client here: it starts the
//! binary with a configuration that names the scripted gateway, connects to
//! its socket, sends `session.open` with the profile and `turn.start` with
//! the parts, and reads `events.follow` and `export`.
//!
//! The kit is a surface of RUN-26 (HTEST-10). So H.5 also has this driver do
//! the following, none of which it does yet:
//!
//! - make a key for each run, write a configuration that names the kit as a
//!   surface with that key, and bind with the key each prompt part for which
//!   a scenario states the evidence `kit`, in the form of evidence and of
//!   signature the records crate defines. A part that states the role of a
//!   direct command and has no evidence is to be sent unbound;
//! - make each bound part's evidence with [`crate::driver::Captures::evidence`]
//!   of one `Captures` for the session, which writes the records crate's
//!   record with the identifier of the part's capture (AGENT-50): a new one
//!   for each part, the same one for the parts whose evidence states the same
//!   `capture` name, and none where the evidence states `no_capture`;
//! - send the session's profile with `session.open`, together with each
//!   profile of [`Setup::profiles`], which are the child profiles it names
//!   (RUN-13), and return [`DriverError::Refused`] with the class when the
//!   binary refuses `session.open`;
//! - read the events from a position for [`Session::events_from`];
//! - send a prompt part that states an image as the records crate writes an
//!   image part, with the bytes of the fixture file the part names;
//! - report each identifier the binary minted, which the control protocol
//!   returns, through [`Session::identifiers`], for the comparison of two
//!   worlds (HTEST-12);
//! - for the interruption sweep (HTEST-15), pass [`Setup::halt_after_events`]
//!   to the first process it starts, as the option of the binary that sets
//!   the store's `halt_after_events`, return true from
//!   [`Driver::halts_after_events`], and report from [`Session::halted`]
//!   whether that process has exited.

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
