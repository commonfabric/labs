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
//! of a direct command and has no evidence is sent unbound. The form of the
//! evidence and of its signature is the records crate's, and the kit defines
//! none.
//!
//! Evidence names the surface's capture of the command by an identifier, and
//! a capture authorizes one turn (AGENT-50). The driver takes the identifier
//! of each bound part from one [`crate::driver::Captures`] for the session:
//! a new one for each part, and the same one for the parts whose evidence
//! states the same `capture` name.
//!
//! The driver sends the session's profile with `session.open`, together
//! with each profile of [`Setup::profiles`], which are the child profiles
//! it names (RUN-13). It returns [`DriverError::Refused`] when the binary
//! refuses `session.open`, and reads events from a position for
//! [`Session::events_from`]. It sends a prompt part that states an image as
//! the records crate writes an image part, with the bytes of the fixture
//! file the part names. It reports each identifier the binary minted,
//! which the control protocol returns, through [`Session::identifiers`], for
//! the comparison of two worlds (HTEST-12).
//!
//! For the interruption sweep (HTEST-15) the driver passes
//! [`Setup::halt_after_events`] to the first process it starts, as the
//! option of the binary that sets the store's `halt_after_events`. It
//! returns true from [`Driver::halts_after_events`], and reports from
//! [`Session::halted`] whether that process has exited.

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
