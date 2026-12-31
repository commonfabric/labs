//! The gateways, connection settings and storage of a harness deployment (AGENT-6).

use std::{collections::BTreeMap, path::PathBuf};

use harness_model::GatewayEntry;
use harness_records::Label;
use serde::Deserialize;

/// The process that started the harness on standard input and output.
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
        assert!(entry.credential_owners.is_empty());
        assert!(!entry.inline_profiles);
        assert!(entry.export_roots.is_empty());
        assert!(entry.default_label.is_public());
    }

    #[test]
    fn configuration_names_each_obsolete_setting() {
        for (settings, field) in [
            (json!({"surfaces":{}}), "surfaces"),
            (json!({"command_line":{}}), "command_line"),
            (
                json!({"connections":{"socket":{"desk":{"commands":{}}}}}),
                "commands",
            ),
            (json!({"destinations":{}}), "destinations"),
            (json!({"gateways":{"example":{"service":{}}}}), "service"),
        ] {
            assert!(
                serde_json::from_value::<Configuration>(settings)
                    .unwrap_err()
                    .to_string()
                    .contains(field)
            );
        }
    }
}
