//! The interface between the kit and a harness under test.
//!
//! A driver starts one harness for one run of a scenario. The harness is a
//! separate process that the kit reaches through its public interfaces only
//! (HTEST-8): the driver gives it the profile, the address of the scripted
//! gateway and of each tool endpoint, and prompt parts, and reads back the
//! events it sends and the export of the session. A driver can also kill the
//! harness's process and start it again over the same store (HTEST-15).
//!
//! Two drivers exist. [`crate::today::Today`] starts today's harness and
//! translates between its chat service and this interface. It is deleted
//! with today's harness. [`crate::binary::Binary`] is the driver of the
//! harness's own binary.

use std::{fmt, path::Path, time::Duration};

use harness_records::Profile;
use serde_json::Value;

use crate::{expect::Export, names::NameTable, scenario::Part, wire::WireFormat};

/// Why a driver could not do what the kit asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverError {
    /// The harness under test has no way to be asked for this. A scenario
    /// that needs it cannot run against this harness.
    Unsupported(String),
    /// The harness, or the driver's connection to it, failed.
    Failed(String),
}

impl fmt::Display for DriverError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(formatter, "not supported by this harness: {what}"),
            Self::Failed(what) => write!(formatter, "the harness failed: {what}"),
        }
    }
}

impl std::error::Error for DriverError {}

/// What a harness under test is started with.
#[derive(Clone, Debug)]
pub struct Setup<'a> {
    /// The profile of the session. The address and the secret of each tool
    /// endpoint the kit serves are already written into its provider's
    /// entry.
    pub profile: &'a Profile,
    /// The URL of the scripted gateway, which the driver writes into the
    /// harness's configuration under the name `profile.model.gateway`.
    pub gateway: &'a str,
    /// The wire format the driver states for that gateway.
    pub format: WireFormat,
    /// A directory that holds the files of the scenario's sandbox fixture,
    /// which the driver gives the harness as the source of the profile's
    /// first mount. It is the same path in both worlds of a scenario.
    pub workspace: &'a Path,
    /// A private directory for the harness's store and configuration. It
    /// outlives a restart, is the same path in both worlds of a scenario,
    /// and holds nothing when a run starts.
    pub state: &'a Path,
}

/// The harness's response to prompt parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Accepted {
    /// The harness accepted the parts.
    Accepted,
    /// The harness refused the request and started nothing.
    Refused {
        /// The class of the refusal, as the harness writes it.
        class: String,
        /// The refusal's message.
        message: String,
    },
}

/// A harness under test, and how the kit names its tools.
pub trait Driver {
    /// A name for the harness, for messages.
    fn name(&self) -> &'static str;

    /// The table of HTEST-16 for this harness.
    fn names(&self) -> NameTable;

    /// The request headers whose values the harness mints for each run and
    /// does not report, named without regard to case. The kit leaves them
    /// out when it compares the requests of two worlds (HTEST-12).
    fn minted_headers(&self) -> &'static [&'static str] {
        &[]
    }

    /// Starts the harness and opens a session with the profile.
    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError>;
}

/// One session of a harness under test.
///
/// An event is the JSON the control protocol sends for it: an object with
/// `kind` and `body` in the form of the records crate's `SentEvent`, with
/// each tool named as this design names it.
pub trait Session {
    /// Starts a turn with these prompt parts.
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError>;

    /// Adds prompt parts to the run in flight (AGENT-49).
    fn message(&mut self, parts: &[Part]) -> Result<Accepted, DriverError>;

    /// Cancels the run in flight.
    fn cancel(&mut self) -> Result<(), DriverError>;

    /// Closes the session.
    fn close(&mut self) -> Result<(), DriverError>;

    /// Waits until the run of the last turn started has ended. Returns
    /// whether it did before `limit` passed.
    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError>;

    /// Every event the session has sent so far, in order.
    fn events(&mut self) -> Result<Vec<Value>, DriverError>;

    /// The export of the session (RUN-12).
    fn export(&mut self) -> Result<Export, DriverError>;

    /// Kills the harness's process without warning (HTEST-15).
    fn kill(&mut self) -> Result<(), DriverError>;

    /// Starts the harness again over the store of the process that was
    /// killed.
    fn start_again(&mut self) -> Result<(), DriverError>;

    /// Each identifier the harness minted for this session, in every
    /// process of it, the killed ones included. An identifier differs from
    /// run to run, and the kit replaces each by its order of first
    /// appearance before it compares the requests of two worlds (HTEST-12).
    fn identifiers(&mut self) -> Vec<String>;

    /// Stops the harness and returns what it wrote to its standard error,
    /// for the message of a scenario that failed.
    fn stop(&mut self) -> String;
}
