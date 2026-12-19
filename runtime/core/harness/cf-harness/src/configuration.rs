//! The harness's configuration: the gateways, the surfaces that can give a
//! command authority, the labels of destinations, and what a connection may
//! do. A value that belongs to one deployment is stated here, and the binary
//! holds a default for none of them (AGENT-6).

use std::{collections::BTreeMap, path::PathBuf};

use harness_model::GatewayEntry;
use harness_records::{Destination, Label};
use serde::Deserialize;

/// The commands something may give: for each surface, by its name, the
/// subjects it may give a command of (RUN-26).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Commands(pub BTreeMap<String, Vec<String>>);

impl Commands {
    /// Whether these hold a command that `subject` gave on `surface`.
    pub fn admit(&self, surface: &str, subject: &str) -> bool {
        self.0
            .get(surface)
            .is_some_and(|subjects| subjects.iter().any(|held| held == subject))
    }

    /// The first surface and subject of these that `named` does not hold.
    fn outside(&self, named: &Self) -> Option<(&str, &str)> {
        self.0.iter().find_map(|(surface, subjects)| {
            subjects
                .iter()
                .find(|subject| !named.admit(surface, subject))
                .map(|subject| (surface.as_str(), subject.as_str()))
        })
    }
}

/// Whose command a prompt of `cf-harness run` is (RUN-26). The process that
/// runs the command is trusted, as the one that starts `serve` on standard
/// input and output is.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandLine {
    /// The surface of the configuration that `run` is.
    pub surface: String,
    /// The person whose command a prompt of the command line is.
    pub subject: String,
}

/// The labels of the destinations a tool's input may leave the deployment
/// for (AGENT-56). A call to a destination with no label is refused under an
/// enforcing mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DestinationLabels {
    /// The open internet.
    pub open_internet: Option<Label>,
    /// A tool endpoint.
    pub tool_endpoint: Option<Label>,
    /// Each site, by its name.
    pub sites: BTreeMap<String, Label>,
}

impl DestinationLabels {
    /// The label of `destination`, where the configuration states one.
    pub fn label(&self, destination: &Destination) -> Option<Label> {
        match destination {
            Destination::OpenInternet {} => self.open_internet.clone(),
            Destination::ToolEndpoint {} => self.tool_endpoint.clone(),
            Destination::Site { site } => self.sites.get(site).cloned(),
        }
    }
}

/// What the connection on standard input and output may do, beside giving
/// the commands of every surface and subject the configuration names: its
/// caller is the process that started the harness (RUN-26).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StandardEntry {
    /// Whether the connection may send a profile with `session.open`, in
    /// place of the name of one (RUN-13). A profile names mounts and tool
    /// endpoints, so a connection that may send one decides what a session
    /// can reach.
    pub inline_profiles: bool,
    /// The label joined with every prompt part that arrives on the
    /// connection (RUN-26).
    pub default_label: Label,
    /// The directories the connection may export a session under. With
    /// none, it may export nothing (RUN-7).
    pub export_roots: Vec<PathBuf>,
}

/// What the connections of the socket that present the secret of one entry
/// may do (RUN-12). An entry that states nothing lets a connection open
/// sessions and no more.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SocketEntry {
    /// The commands a connection may give (RUN-26). Evidence of any other
    /// is not accepted, and its part is context.
    pub commands: Commands,
    /// The owners whose stored model credentials a connection's sessions may
    /// use (RUN-26). A session that names another owner is refused, and so
    /// is one that names none where its gateway's entry would give it the
    /// stored credential of another.
    pub credential_owners: Vec<String>,
    /// As for standard input and output.
    pub inline_profiles: bool,
    /// As for standard input and output.
    pub default_label: Label,
    /// As for standard input and output.
    pub export_roots: Vec<PathBuf>,
}

/// The name of an entry of the socket: lowercase letters, digits, and
/// hyphens. The file that holds the entry's secret is named for it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct EntryName(String);

impl EntryName {
    /// The name of the one entry of a configuration that states none.
    pub fn default_entry() -> Self {
        Self("default".into())
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EntryName {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let held = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        if (1..=64).contains(&text.len()) && text.bytes().all(held) {
            Ok(Self(text))
        } else {
            Err(
                "the name of a connection's entry is 1 to 64 lowercase letters, digits, and hyphens",
            )
        }
    }
}

/// What each kind of connection may do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Connections {
    /// The entries of the Unix socket, by name. The harness makes a secret
    /// for each, and the one a connection presents says which entry it has.
    /// With none stated there is one, `default`, that states nothing.
    pub socket: BTreeMap<EntryName, SocketEntry>,
    /// The connection on standard input and output.
    pub standard_io: StandardEntry,
}

/// What becomes of a run that was in flight when the process ended
/// (RUN-25).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InterruptedRuns {
    /// It is resumed from the log.
    #[default]
    Resume,
    /// It fails with the class `interrupted`.
    Fail,
}

/// How long to keep a closed session and where to archive it (RUN-20).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retention {
    /// Age since the session closed, in milliseconds.
    pub age_ms: u64,
    /// A directory outside the store for completed exports.
    pub export_root: Option<PathBuf>,
}

/// The harness's configuration, the file `configuration.json` of its home.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Configuration {
    /// Delegated request queues followed by `serve --requests`.
    pub requests: Vec<crate::worker::Queue>,
    /// The model gateways, by the name a profile's `model.gateway` states.
    pub gateways: BTreeMap<String, GatewayEntry>,
    /// The surfaces that can give a command authority, by name, each with
    /// the subjects whose commands it captures (AGENT-50).
    pub surfaces: Commands,
    /// Whose command a prompt of `cf-harness run` is. Absent, it is context
    /// and authorizes nothing.
    pub command_line: Option<CommandLine>,
    /// The labels of destinations.
    pub destinations: DestinationLabels,
    /// What a connection may do.
    pub connections: Connections,
    /// The work root, which holds the store. Absent, it is the directory
    /// `store` of the harness's home.
    pub work_root: Option<PathBuf>,
    /// Absent, closed sessions stay in the store.
    pub retention: Option<Retention>,
    /// What becomes of a run that was in flight when the process ended.
    pub interrupted_runs: InterruptedRuns,
    /// After how many milliseconds with no run in flight a session leaves
    /// this process's memory and its providers are closed, where its
    /// profile states no time (TOOL-1). Absent, it is five minutes.
    pub idle_ms: Option<u64>,
}

impl Configuration {
    /// Refuses a right to give commands that names a surface or a subject
    /// the configuration's `surfaces` do not: it would give none.
    pub fn check(&self) -> Result<(), String> {
        let refused = |whose: &str, (surface, subject): (&str, &str)| {
            format!(
                "{whose} may give commands of `{subject}` on the surface `{surface}`, and \
                 `surfaces` does not name the two."
            )
        };
        for (name, entry) in &self.connections.socket {
            if let Some(outside) = entry.commands.outside(&self.surfaces) {
                let whose = format!("The socket's entry `{}`", name.as_str());
                return Err(refused(&whose, outside));
            }
        }
        match &self.command_line {
            Some(stated) if !self.surfaces.admit(&stated.surface, &stated.subject) => Err(refused(
                "The command line",
                (&stated.surface, &stated.subject),
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_member_the_configuration_does_not_define_is_refused() {
        for document in [
            json!({ "gateway": {} }),
            json!({ "connections": { "standard_io": { "inline": true } } }),
            json!({ "connections": { "socket": { "desktop": { "secret": "x" } } } }),
            json!({ "connections": { "socket": { "../desktop": {} } } }),
            json!({ "connections": { "standard_io": { "commands": {} } } }),
        ] {
            assert!(
                serde_json::from_value::<Configuration>(document.clone()).is_err(),
                "{document}"
            );
        }
    }

    #[test]
    fn run_12_an_entry_that_states_nothing_may_open_sessions_and_no_more() {
        let entry: SocketEntry = serde_json::from_value(json!({})).unwrap();
        assert_eq!(entry.commands, Commands::default());
        assert!(entry.credential_owners.is_empty());
        assert!(!entry.inline_profiles);
        assert!(entry.export_roots.is_empty());
        assert!(entry.default_label.is_public());
    }

    #[test]
    fn run_26_a_right_to_give_a_command_names_a_surface_and_a_subject_of_the_configuration() {
        let check = |commands: serde_json::Value, line: serde_json::Value| {
            let configuration: Configuration = serde_json::from_value(json!({
                "surfaces": { "console": ["did:key:z6MkAda"] },
                "connections": { "socket": { "desktop": { "commands": commands } } },
                "command_line": line,
            }))
            .unwrap();
            configuration.check()
        };
        let ada = json!({ "console": ["did:key:z6MkAda"] });
        assert_eq!(check(ada.clone(), json!(null)), Ok(()));
        let bea = json!({ "console": ["did:key:z6MkAda", "did:key:z6MkBea"] });
        assert!(check(bea, json!(null)).unwrap_err().contains("z6MkBea"));
        let other = json!({ "other": ["did:key:z6MkAda"] });
        assert!(check(other, json!(null)).unwrap_err().contains("`desktop`"));
        let line = json!({ "surface": "console", "subject": "did:key:z6MkBea" });
        assert!(check(ada, line).unwrap_err().contains("command line"));
    }

    #[test]
    fn a_destination_has_the_label_the_configuration_states_and_no_other() {
        let labels: DestinationLabels = serde_json::from_value(json!({
            "open_internet": { "confidentiality": [], "integrity": [] },
            "sites": { "shop.example": { "confidentiality": [], "integrity": [] } },
        }))
        .unwrap();
        let site = |site: &str| Destination::Site { site: site.into() };
        assert!(labels.label(&Destination::OpenInternet {}).is_some());
        assert!(labels.label(&site("shop.example")).is_some());
        assert!(labels.label(&site("other.example")).is_none());
        assert!(labels.label(&Destination::ToolEndpoint {}).is_none());
    }
}
