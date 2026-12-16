//! The interface between the kit and a harness under test.
//!
//! A driver starts one harness for one run of a scenario. The harness is a
//! separate process that the kit reaches through its public interfaces only
//! (HTEST-8): the driver gives it the profile, the address of the scripted
//! gateway and of each tool endpoint, and prompt parts, and reads back the
//! events it sends and the export of the session. A driver can also kill the
//! harness's process and start it again over the same store, and a driver
//! whose harness can end its own process once its store holds a number of
//! events lets the kit interrupt a run at each stored event's boundary
//! (HTEST-15, [`crate::sweep`]).
//!
//! Two drivers exist. [`crate::today::Today`] starts today's harness and
//! translates between its chat service and this interface. It is deleted
//! with today's harness. [`crate::binary::Binary`] is the driver of the
//! harness's own binary, and speaks the control protocol to it.

use std::{collections::BTreeMap, fmt, path::Path, time::Duration};

use harness_records::{CapturedCommand, Digest, Label, Profile, PromptEvidence};
use serde_json::{Map, Value};

use crate::{expect::Export, names::NameTable, scenario::Part, wire::WireFormat};

/// Why a driver could not do what the kit asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverError {
    /// The harness under test has no way to be asked for this. A scenario
    /// that needs it cannot run against this harness.
    Unsupported(String),
    /// The harness, or the driver's connection to it, failed.
    Failed(String),
    /// The harness refused to open the session, and no session exists.
    Refused {
        /// The class of the refusal, as the harness writes it.
        class: String,
        /// The refusal's message.
        message: String,
        /// The field at fault, where the harness names one (RUN-14).
        field: Option<String>,
    },
}

impl fmt::Display for DriverError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(formatter, "not supported by this harness: {what}"),
            Self::Failed(what) => write!(formatter, "the harness failed: {what}"),
            Self::Refused {
                class,
                message,
                field,
            } => {
                write!(
                    formatter,
                    "the harness refused the session: {class}: {message}"
                )?;
                match field {
                    Some(field) => write!(formatter, " (`{field}`)"),
                    None => Ok(()),
                }
            }
        }
    }
}

impl std::error::Error for DriverError {}

/// The capture identifiers of one session's bound prompt parts (AGENT-50).
/// A surface gives each capture of a command an identifier, and a capture
/// authorizes one turn, so a driver that binds parts as the kit's surface
/// gives each bound part an identifier from here.
#[derive(Clone, Debug, Default)]
pub struct Captures {
    named: BTreeMap<String, String>,
    minted: usize,
}

impl Captures {
    /// The identifier of the capture a part presents. `name` is the capture
    /// name the part's evidence states, if it states one: a part with none
    /// is a capture of its own, and the parts of a session that state one
    /// name present the same capture.
    pub fn identifier(&mut self, name: Option<&str>) -> String {
        if let Some(identifier) = name.and_then(|name| self.named.get(name)) {
            return identifier.clone();
        }
        self.minted += 1;
        let identifier = format!("kit-capture-{}", self.minted);
        if let Some(name) = name {
            self.named.insert(name.to_owned(), identifier.clone());
        }
        identifier
    }
}

/// The source, the kernel's name, and the slot the kit's surface states
/// for each command it captures.
const KIT_SOURCE: &str = "harness-kit";

impl Captures {
    /// The evidence the kit's surface `surface` gives `text`, a direct
    /// command `subject` gave: the records crate's record, with the
    /// identifier of the capture `name` presents. With `no_capture`, the
    /// evidence names no capture, which the loop does not accept
    /// (AGENT-50).
    pub fn evidence(
        &mut self,
        surface: &str,
        subject: &str,
        name: Option<&str>,
        no_capture: bool,
        text: &str,
    ) -> PromptEvidence {
        let captured = CapturedCommand {
            source: KIT_SOURCE.into(),
            kernel_name: KIT_SOURCE.into(),
            surface: surface.into(),
            subject: subject.into(),
            capture: self.identifier(name),
            slot_digest: Digest::of(KIT_SOURCE.as_bytes()).to_bytes(),
            label: Label::default(),
        };
        let mut evidence = PromptEvidence::direct_command(captured, text);
        if no_capture {
            evidence.influence.0.event_id = None;
        }
        evidence
    }
}

/// What a harness under test is started with.
#[derive(Clone, Debug)]
pub struct Setup<'a> {
    /// Only tier two can start a container (HTEST-14).
    pub tier: crate::scenario::Tier,
    /// The profile of the session. The address and the secret of each tool
    /// endpoint the kit serves are already written into its provider's
    /// entry.
    pub profile: &'a Profile,
    /// The child profiles the session's profile names, by name. A driver
    /// that sends the profile with the opening of the session sends these
    /// with it (RUN-13).
    pub profiles: &'a BTreeMap<String, Profile>,
    /// The URL of the scripted gateway, which the driver writes into the
    /// harness's configuration under the name `profile.model.gateway`.
    pub gateway: &'a str,
    /// The wire format the driver states for that gateway.
    pub format: WireFormat,
    /// What the harness's configuration says of a gateway beside what the
    /// kit states of each: a merge patch of its entry, by its name, or null
    /// for one the configuration does not name.
    pub gateways: &'a Map<String, Value>,
    /// A directory that holds the files of the scenario's sandbox fixture,
    /// which the driver gives the harness as the source of the profile's
    /// first mount. It is the same path in both worlds of a scenario.
    pub workspace: &'a Path,
    /// A private directory for the harness's store and configuration. It
    /// outlives a restart, is the same path in both worlds of a scenario,
    /// and holds nothing when a run starts.
    pub state: &'a Path,
    /// For a driver that says it can ([`Driver::halts_after_events`]): the
    /// harness's first process ends itself, as a kill would end it, once
    /// its store holds this many events of the session. A process the
    /// driver starts again does not end itself.
    pub halt_after_events: Option<usize>,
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

    /// Changes the input of a call the script has the model make into what
    /// a model of this harness writes for the same thing, where the harness
    /// reads from a call's input what this design reads from a profile.
    /// `profiles` are the scenario's named profiles.
    fn adapt_call(&self, tool: &str, input: &mut Value, profiles: &BTreeMap<String, Profile>) {
        let _ = (tool, input, profiles);
    }

    /// Whether the harness can be started so that its process ends itself
    /// once its store holds a number of events (HTEST-15). The kit kills a
    /// harness at a stored event's boundary in this way, since from outside
    /// the process it cannot tell when an event has been stored.
    fn halts_after_events(&self) -> bool {
        false
    }

    /// Starts the harness and opens a session with the profile. A harness
    /// that refuses the session gives [`DriverError::Refused`]. A harness
    /// whose process ended itself with the event of the opening gives the
    /// session, for the kit to start again.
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
    /// whether it did before `limit` passed. A wait on a harness whose
    /// process has ended returns at once.
    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError>;

    /// Waits for a matching event on the control connection, including
    /// events already followed. A timeout or the end of the stream returns
    /// false.
    fn await_event(
        &self,
        _limit: Duration,
        _matches: &dyn Fn(&Value) -> bool,
    ) -> Result<bool, DriverError> {
        Err(DriverError::Unsupported(
            "following a session's events".into(),
        ))
    }

    /// Every event the session's store holds, in order, as the control
    /// protocol sends them. Their number is the number of stored events
    /// that [`Setup::halt_after_events`] counts.
    fn events(&mut self) -> Result<Vec<Value>, DriverError>;

    /// The events after the first `after` of the session, read from the
    /// harness as a caller reads them from a position it holds (RUN-8).
    fn events_from(&mut self, after: usize) -> Result<Vec<Value>, DriverError> {
        let _ = after;
        Err(DriverError::Unsupported(
            "reading a session's events from a position".into(),
        ))
    }

    /// The export of the session (RUN-12).
    fn export(&mut self) -> Result<Export, DriverError>;

    /// Kills the harness's process without warning (HTEST-15).
    fn kill(&mut self) -> Result<(), DriverError>;

    /// Whether the harness's process ended itself at the boundary
    /// [`Setup::halt_after_events`] names and has not been started again.
    /// While it has, each other request of the session fails.
    fn halted(&mut self) -> Result<bool, DriverError> {
        Ok(false)
    }

    /// Starts the harness again over the store of the process that was
    /// killed or that ended itself.
    fn start_again(&mut self) -> Result<(), DriverError>;

    /// Each identifier the harness minted for this session, in every
    /// process of it, the killed ones included. An identifier differs from
    /// run to run, and the kit replaces each by its order of first
    /// appearance before it compares the requests of two worlds (HTEST-12).
    fn identifiers(&mut self) -> Vec<String>;

    /// Each way a message or a file the harness wrote breaks its committed
    /// schema (T-RUN-8). A harness whose messages have none says nothing.
    fn breaches(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Stops the harness and returns what it wrote to its standard error,
    /// for the message of a scenario that failed.
    fn stop(&mut self) -> String;

    /// How many processes that the harness started are there once it has
    /// been stopped (AGENT-18).
    fn left_running(&mut self) -> Result<usize, DriverError> {
        Err(DriverError::Unsupported(
            "finding the processes the harness left".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_bound_part_is_a_capture_of_its_own_unless_two_state_one_name() {
        let mut captures = Captures::default();
        let first = captures.identifier(None);
        let named = captures.identifier(Some("first"));
        let second = captures.identifier(None);
        assert_ne!(first, second);
        assert_ne!(first, named);
        assert_ne!(second, named);
        assert_eq!(captures.identifier(Some("first")), named);
        assert_ne!(captures.identifier(Some("other")), named);
    }

    #[test]
    fn evidence_names_the_capture_its_part_presents_unless_it_states_none() {
        let mut captures = Captures::default();
        let first = captures.evidence("kit", "did:key:z6MkKitOwner", Some("a"), false, "Go.");
        let again = captures.evidence("kit", "did:key:z6MkKitOwner", Some("a"), false, "Go.");
        let other = captures.evidence("kit", "did:key:z6MkKitOwner", None, false, "Go.");
        assert!(first.capture().is_some());
        assert_eq!(first.capture(), again.capture());
        assert_ne!(first.capture(), other.capture());
        let none = captures.evidence("kit", "did:key:z6MkKitOwner", None, true, "Go.");
        assert_eq!(none.capture(), None);
    }
}
