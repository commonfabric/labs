//! The snapshot of a session's configuration (AGENT-7, AH-INV-2).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    ids::{
        AttributionValue, CallId, IdempotencyKey, ProfileName, ProviderName, RunId, SessionId,
        Timestamp, ToolName,
    },
    profile::{EnforcementMode, SnapshotProfile},
    raw::CallerRecord,
    schema::Stamp,
    tool::ToolDescriptor,
};

/// The wire format a gateway adapter speaks to its gateway (AGENT-21). A
/// session's configuration states it, and it is never inferred from a
/// model's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WireFormat {
    /// The OpenAI Responses format.
    Responses,
    /// The OpenAI chat completions format.
    ChatCompletions,
    /// The Codex Responses stream.
    CodexResponses,
}

/// The model a session uses, with what the adapter reports of it (AGENT-20,
/// AGENT-21).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelSnapshot {
    /// The gateway entry.
    pub gateway: String,
    /// The gateway adapter.
    pub adapter: String,
    /// The wire format the adapter speaks to the gateway.
    pub format: WireFormat,
    /// The model's name.
    pub model: String,
    /// The model's context size in tokens, where the adapter reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// The model service's own tools the session uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_tools: Vec<String>,
    /// The controls passed to the model service.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub controls: Map<String, Value>,
    /// Whether the model service compacts a context itself.
    pub compacts: bool,
}

/// The credential a session uses for its model service (AGENT-22). The
/// credential itself never appears in a record (RUN-21).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialBinding {
    /// The credential's owner.
    pub owner: String,
    /// Where the credential came from.
    pub source: String,
    /// A mark the gateway adapter derives from the account the credential
    /// belongs to or, for a stored key, makes for its owner. The mark tells
    /// two apart, so a snapshot changed to name another owner is refused a
    /// restore (RUN-5). It is never the account's identifier itself
    /// (RUN-21).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// What became of a provider when the session was accepted (RUN-14).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum ProviderState {
    /// The provider opened.
    Opened,
    /// The session does not require the provider, it did not open, and its
    /// tools are left out.
    LeftOut {
        /// Why it did not open, for an operator.
        reason: String,
    },
}

/// Why the model of a session is not offered a tool that the profile allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NotOffered {
    /// The label of the tool's description is above the ceiling, or is not
    /// known (AGENT-28).
    DescriptionLabel,
    /// The tool changes something, and nothing bounds the change (AGENT-29).
    UnboundedChange,
    /// The loop cannot check an input against the tool's schema (AGENT-29).
    InputSchema,
    /// The loop cannot check a result against a schema that the tool declares
    /// (AGENT-15, AGENT-29).
    ResultSchema,
}

/// A provider as the session was accepted with it (AGENT-7). Its entry, with
/// its trust kind, is in the snapshot's profile under the same name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderSnapshot {
    /// Host commitments fixed at opening, never part of a model description.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sinks: BTreeMap<String, crate::Sink>,
    /// The provider's name in the profile.
    pub name: ProviderName,
    /// Whether it opened.
    pub state: ProviderState,
    /// The tools it described.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDescriptor>,
    /// Those of its tools that the profile allows and the session's model is
    /// not offered, each with why.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub not_offered: BTreeMap<String, NotOffered>,
    /// The authority its tools that run outside the sandbox use (TOOL-11,
    /// AH-TOOL-7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
}

/// Who supplied a field of the attribution (AGENT-24, AH-DIAG-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AttributionSource {
    /// The caller supplied it.
    Caller,
    /// The harness inferred it.
    Harness,
}

/// One field of the attribution, with who supplied it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttributionField {
    /// The value.
    pub value: AttributionValue,
    /// Who supplied it.
    pub source: AttributionSource,
}

/// Declares the attribution's fields once, for the record a session keeps
/// and for what a caller supplies.
macro_rules! attribution {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        /// The attribution a session's model requests carry to a gateway
        /// (AGENT-24). These are all of its fields. None holds prompt text,
        /// tool content, an identifier of a person, or a secret.
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        pub struct Attribution {
            $(
                $(#[$doc])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $field: Option<AttributionField>,
            )*
        }

        /// The attribution a caller supplies when it opens a session. A
        /// value over its bound refuses the session.
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        pub struct SuppliedAttribution {
            $(
                $(#[$doc])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $field: Option<AttributionValue>,
            )*
        }

        /// The names of the attribution's fields.
        pub const ATTRIBUTION_FIELDS: &[&str] = &[$(stringify!($field)),*];
    };
}

attribution!(
    /// The kind of program that started the session.
    invoker,
    /// A name for the session's requests as a group.
    session,
    /// A name for the machine, the same from one session to the next.
    principal,
    /// The command of the binary that started the session.
    command,
    /// The run of a continuous-integration system.
    ci,
    /// The class of work the caller asked for.
    dispatch,
    /// The coding agent whose session started the harness.
    agent,
    /// The service that started the harness.
    service,
);

/// A way in which a session runs with reduced assurance (RUN-24,
/// AH-DIAG-2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum ReducedAssurance {
    /// The enforcement mode is weaker than enforcing.
    Mode {
        /// The mode.
        mode: EnforcementMode,
    },
    /// A provider is unvouched.
    UnvouchedProvider {
        /// The provider.
        provider: ProviderName,
    },
    /// The sandbox has general network access.
    GeneralNetwork,
}

/// The run that started a child session (AGENT-39).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParentRef {
    /// The parent's session.
    pub session: SessionId,
    /// The parent's run.
    pub run: RunId,
    /// The `delegate` call that started the child.
    pub call: CallId,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// The snapshot of a session's configuration, durable before the first model
/// request (AGENT-7, AH-INV-1, AH-INV-2). A session is restored only when
/// the configuration that bears authority still agrees with it (RUN-5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    /// The caller supplied the profile's prompt label at session open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prompt_from_request: bool,
    /// The record's schema.
    pub schema: Stamp<Snapshot>,
    /// The session.
    pub session: SessionId,
    /// When the session was opened.
    pub opened: Timestamp,
    /// The idempotency key the session was opened with (RUN-4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<IdempotencyKey>,
    /// The name of the profile, where the session was opened from a named
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<ProfileName>,
    /// The profile as the session was accepted with it, with the digest of
    /// each secret in place of the secret. It holds the limits, the ceiling, the
    /// enforcement mode, the mounts, the working directory, and each
    /// provider's entry.
    pub profile: SnapshotProfile,
    /// The model.
    pub model: ModelSnapshot,
    /// The credential's owner and where the credential came from.
    pub credential: CredentialBinding,
    /// The directory on the host that the working directory resolves to.
    pub workspace: String,
    /// The providers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<ProviderSnapshot>,
    /// The session's tools: those the profile allows among those its
    /// providers described, and the loop's tools it is offered. The list is
    /// fixed when the session is accepted (TOOL-4).
    pub tools: Vec<ToolName>,
    /// Each way in which the session runs with reduced assurance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reduced_assurance: Vec<ReducedAssurance>,
    /// The attribution of the session's model requests.
    pub attribution: Attribution,
    /// How many firings of rules lead from an act of a person to the session's
    /// request (VIEW-70). A child has the count of its parent.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hops: u32,
    /// The run that started the session, for a child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentRef>,
    /// The caller's record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<CallerRecord>,
    /// The child profiles the session was opened with beside its profile,
    /// each with the digest of each secret in the secret's place. A child
    /// started after a resume uses the profile the session was opened with
    /// (RUN-13).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub child_profiles: BTreeMap<ProfileName, SnapshotProfile>,
}

impl Snapshot {
    /// Stored snapshots through revision 8 can omit the recipient. They
    /// grant no private access, including in profiles for future children.
    /// Normalize only those endpoints, leaving new declarations mandatory.
    pub fn normalize_endpoints(doc: &mut Value) -> bool {
        if !matches!(
            doc.pointer("/schema/revision").and_then(Value::as_u64),
            Some(1..=8)
        ) {
            return false;
        }
        let upgrade = |profile: &mut Value| {
            if let Some(providers) = profile.get_mut("providers").and_then(|p| p.as_array_mut()) {
                for provider in providers {
                    if let Some(endpoint) = provider
                        .pointer_mut("/source/tool_endpoint")
                        .and_then(|v| v.as_object_mut())
                    {
                        if let Some(spaces) = endpoint.get("spaces")
                            && !spaces
                                .as_array()
                                .is_some_and(|v| v.iter().all(Value::is_string))
                        {
                            continue;
                        }
                        endpoint.remove("spaces");
                        endpoint.insert("recipient".into(), "everyone".into());
                    }
                }
            }
        };
        if let Some(profile) = doc.get_mut("profile") {
            upgrade(profile);
        }
        if let Some(children) = doc
            .get_mut("child_profiles")
            .and_then(|v| v.as_object_mut())
        {
            children.values_mut().for_each(upgrade);
        }
        true
    }

    /// The tools of providers the model was offered when the session opened.
    pub fn offered_by_providers(&self) -> impl Iterator<Item = &ToolDescriptor> {
        self.tools
            .iter()
            .filter_map(|name| self.command(name.as_str()).map(|(tool, _)| tool))
    }

    /// A child may change an outside destination only with a tool that
    /// could make that change when the parent started the child. A new
    /// description cannot expand the grant (AGENT-55).
    pub fn grants_change(&self, name: &str, target: crate::Leaving) -> bool {
        let Some((provider, entry)) = self.provider_for(name) else {
            return false;
        };
        provider.tools.iter().any(|tool| {
            tool.name.as_str() == name
                && self.tools.contains(&tool.name)
                && entry.leaving(tool.effect.widest(), tool.runs_in, &self.profile.network)
                    == Some(target)
        })
    }

    /// The provider and profile entry that together allow the named tool.
    pub fn provider_for(
        &self,
        name: &str,
    ) -> Option<(
        &ProviderSnapshot,
        &crate::profile::ProviderEntry<crate::profile::SecretDigest>,
    )> {
        self.providers
            .iter()
            .zip(&self.profile.providers)
            .find(|(provider, entry)| {
                entry.name == provider.name
                    && entry.tools.iter().any(|t| t.as_str() == name)
                    && provider.tools.iter().any(|t| t.name.as_str() == name)
            })
    }

    /// The catalog row from the provider whose entry lists this name.
    pub fn command(&self, name: &str) -> Option<(&ToolDescriptor, Option<&crate::Sink>)> {
        let (provider, _) = self.provider_for(name)?;
        let tool = provider.tools.iter().find(|t| t.name.as_str() == name)?;
        Some((tool, provider.sinks.get(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Destination, Recipient};
    use commonfabric_core_kernel::Recipient as KernelRecipient;
    use serde_json::json;

    const SESSION: &str = include_str!("../examples/Snapshot.session.json");

    #[test]
    fn forwarding_a_tool_input_outside_the_deployment_changes_its_recipient() {
        let mut session: Snapshot = serde_json::from_str(SESSION).unwrap();
        let outside = crate::Leaving {
            to: Recipient::Everyone,
            changes: true,
        };
        assert!(!session.grants_change("finish", outside));
        assert!(!session.grants_change("list_flavors", outside));
        assert!(session.command("finish").is_none());
        assert_eq!(
            session.command("save_note").unwrap().0.name.as_str(),
            "save_note"
        );
        assert_eq!(session.profile.providers[0].recipient(), None);
        let entry = &mut session.profile.providers[1];
        for destination in [
            Destination::ToolEndpoint {},
            Destination::Site {
                site: "https://example.com".into(),
            },
            Destination::OpenInternet {},
        ] {
            entry.destination = Some(destination);
            assert_eq!(
                entry.recipient().map(KernelRecipient::from),
                Some(KernelRecipient::Everyone)
            );
        }
        entry.destination = None;
        assert_eq!(
            entry.recipient().map(KernelRecipient::from),
            Some(KernelRecipient::Service)
        );
    }

    #[test]
    fn only_the_provider_that_offered_a_tool_grants_its_outside_change() {
        let mut session: Snapshot = serde_json::from_str(SESSION).unwrap();
        let outside = crate::Leaving {
            to: Recipient::Everyone,
            changes: true,
        };
        session.profile.providers[1].destination = None;
        let mut other = session.profile.providers[1].clone();
        other.name = "other".into();
        other.destination = Some(Destination::OpenInternet {});
        session.profile.providers.push(other);
        assert!(!session.grants_change("save_note", outside));
        session.profile.providers[1].destination = Some(Destination::OpenInternet {});
        assert!(session.grants_change("save_note", outside));
    }

    #[test]
    fn a_transfer_uses_only_the_tools_the_session_offered() {
        let mut session: Snapshot = serde_json::from_str(SESSION).unwrap();
        session.tools.retain(|tool| tool.as_str() != "save_note");
        let names: Vec<_> = session
            .offered_by_providers()
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["run_command", "read_file", "list_flavors", "confirm_order"]
        );
        assert!(!session.grants_change(
            "save_note",
            crate::Leaving {
                to: Recipient::Everyone,
                changes: true,
            }
        ));
    }

    #[test]
    fn a_transfer_depends_on_where_the_provider_runs_and_who_receives_its_input() {
        use crate::{EffectClass, Leaving, NetworkPosture, ProviderSource, RunsIn};
        let mut session: Snapshot = serde_json::from_str(SESSION).unwrap();
        let local = NetworkPosture::None {};
        let online = NetworkPosture::General {};
        let entry = &mut session.profile.providers[0];
        assert_eq!(
            entry.leaving(EffectClass::Change, RunsIn::Sandbox, &local),
            None
        );
        assert_eq!(
            entry.leaving(EffectClass::Read, RunsIn::Sandbox, &online),
            Some(Leaving {
                to: Recipient::Everyone,
                changes: true
            })
        );
        entry.source = ProviderSource::BuiltIn {
            provider: "fabric".into(),
            settings: Map::new(),
        };
        assert_eq!(
            entry.leaving(EffectClass::Change, RunsIn::Service, &online),
            None
        );
        assert_eq!(
            entry.leaving(EffectClass::External, RunsIn::Service, &local),
            Some(Leaving {
                to: Recipient::Deployment,
                changes: true
            })
        );
    }

    #[test]
    fn a_transfer_uses_a_numbered_release_only_on_a_closed_provider_input() {
        use commonfabric_core_kernel::Check;
        let context: crate::CallContext =
            serde_json::from_str(include_str!("../examples/CallContext.change.json")).unwrap();
        let session: Snapshot = serde_json::from_str(SESSION).unwrap();
        let mut tool = session.command("save_note").unwrap().0.clone();
        let target = crate::Leaving {
            to: Recipient::Everyone,
            changes: true,
        };
        let send = |selected| target.may_leave(Some(&context.ceiling), &context.evidence, selected);
        tool.input_schema = json!({"type":"object","additionalProperties":false});
        let input = json!({"cf_release":{"command":1,"reason":"Share the note"}});
        assert_eq!(tool.release(&input), Some(0));
        assert_eq!(send(tool.release(&input)), Ok(()));
        assert_eq!(send(Some(1)), Err(Check::Readers));
        for release in [
            json!({"command":0,"reason":"Share the note"}),
            json!({"command":1,"reason":" "}),
            json!({"command":1,"reason":"Share the note","extra":true}),
        ] {
            assert_eq!(
                send(tool.release(&json!({"cf_release":release}))),
                Err(Check::Readers)
            );
        }
        for schema in [
            json!({"type":"object"}),
            json!({"type":"object","properties":{"cf_release":{}},"additionalProperties":false}),
        ] {
            tool.input_schema = schema;
            assert_eq!(tool.release(&input), None);
        }
    }

    #[test]
    fn a_transfer_accounts_for_the_mount_named_by_a_valid_request() {
        use crate::Mount;
        let mounts = [Mount {
            source: "/repo".into(),
            target: "/workspace".into(),
            label: None,
            writable: false,
        }];
        assert!(Mount::file(&mounts, "/workspace", "./notes", false).is_some());
        for name in [".", "../notes", "a/../notes", "notes\0"] {
            assert!(Mount::file(&mounts, "/workspace", name, false).is_none());
        }
        assert!(Mount::file(&mounts, "/workspace", "notes", true).is_none());
        assert!(Mount::valid_shell(
            &json!({"command":"pwd","terminal":"run_1.a-b"})
        ));
        for terminal in ["", "-run", "a/b", "a b", &"a".repeat(33)] {
            assert!(!Mount::valid_shell(
                &json!({"command":"pwd","terminal":terminal})
            ));
        }
    }

    #[test]
    fn an_old_snapshot_grants_no_private_access_even_to_a_future_child() {
        let mut doc: Value = serde_json::from_str(SESSION).unwrap();
        let endpoint = &mut doc["profile"]["providers"][1]["source"]["tool_endpoint"];
        endpoint.as_object_mut().unwrap().remove("recipient");
        endpoint["spaces"] = json!(["bakery"]);
        doc["child_profiles"]["research"]["providers"] = doc["profile"]["providers"].clone();
        assert!(!Snapshot::normalize_endpoints(&mut doc));
        assert!(serde_json::from_value::<Snapshot>(doc.clone()).is_err());

        doc["schema"]["revision"] = json!(8);
        let mut malformed = doc.clone();
        malformed["profile"]["providers"][1]["source"]["tool_endpoint"]["spaces"] = json!([42]);
        assert!(Snapshot::normalize_endpoints(&mut malformed));
        assert!(serde_json::from_value::<Snapshot>(malformed).is_err());

        assert!(Snapshot::normalize_endpoints(&mut doc));
        let snapshot: Snapshot = serde_json::from_value(doc).unwrap();
        for profile in std::iter::once(&snapshot.profile).chain(snapshot.child_profiles.values()) {
            let mut entry = profile.providers[1].clone();
            entry.destination = None;
            assert_eq!(entry.recipient(), Some(Recipient::Everyone));
        }
    }
}
