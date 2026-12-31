//! The capability description (RUN-2, AH-CAP-1, AH-CAP-2). It sends no model
//! request. Given a profile, it opens the profile's providers to learn which
//! tools a session would be offered, and closes them again.

use std::collections::BTreeMap;

use harness_loop::Offer;
use harness_model::ModelGateways;
use harness_records::{
    CapabilityDescription, ChildProfileDescription, DescribeParams, EnforcementMode, LoopTool,
    METHODS, Profile, ProfileChoice, ProfileDescription, ProfileName, ProfileOwed, ProtocolError,
    REPEATABLE_PROFILE_FIELDS, RunsIn, SessionOpenParams, Stamp, ToolDescriptor, ToolName,
    schema_revisions,
};

use crate::{
    service::{Grant, Service, refusal},
    wiring::BUILT_IN_PROVIDERS,
};

/// The features of the control protocol, beside its methods. A caller uses
/// one only where the description lists it (AH-CAP-3).
pub const FEATURES: &[&str] = &[
    // `session.open` and `turn.start` take an idempotency key (RUN-4).
    "idempotency.keys",
    // `connect` takes the keys of the sessions the connection asks to see
    // (RUN-12).
    "session.keys",
    // `events.read` and `events.follow` start at a position (RUN-8).
    "events.position",
    // Both take a ceiling of the caller's own (RUN-10).
    "events.ceiling",
    // A follow is sent notices (RUN-8).
    "events.notices",
    // A prompt part can be an image and carry its bytes (AGENT-50).
    "prompt.image",
    // `session.open` takes a profile, where the configuration lets the
    // connection send one (RUN-13).
    "profile.inline",
];

/// The description with no profile.
pub fn capabilities() -> CapabilityDescription {
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    CapabilityDescription {
        schema: Stamp::current(),
        features: names(FEATURES),
        methods: METHODS.iter().map(|method| method.name.into()).collect(),
        loop_tools: LoopTool::ALL
            .into_iter()
            .map(|tool| tool.descriptor(&[]).name)
            .collect(),
        // The provider of tool endpoints is selected by an entry that names
        // an endpoint, and each other one by its name.
        providers: BUILT_IN_PROVIDERS
            .iter()
            .chain(&["external-tools"])
            .map(|name| (*name).to_owned())
            .collect(),
        adapters: ModelGateways::adapters()
            .into_iter()
            .map(|(name, _)| name.into())
            .collect(),
        enforcement_modes: vec![
            EnforcementMode::Disabled,
            EnforcementMode::Observe,
            EnforcementMode::EnforceExplicit,
            EnforcementMode::EnforceStrict,
        ],
        repeatable_profile_fields: names(REPEATABLE_PROFILE_FIELDS),
        schemas: schema_revisions(),
        profile: None,
    }
}

/// The names of the tools that run in the sandbox, and of those that do not
/// (TOOL-11).
fn divided(tools: &[ToolDescriptor]) -> (Vec<ToolName>, Vec<ToolName>) {
    let named = |inside: bool| {
        tools
            .iter()
            .filter(|tool| (tool.runs_in == RunsIn::Sandbox) == inside)
            .map(|tool| tool.name.clone())
            .collect()
    };
    (named(true), named(false))
}

async fn offer(
    service: &Service,
    grant: &Grant,
    profile: ProfileChoice,
    child_profiles: &BTreeMap<ProfileName, Profile>,
) -> Result<Offer, ProtocolError> {
    let params = SessionOpenParams {
        prompt_confidentiality: None,
        profile,
        child_profiles: child_profiles.clone(),
        idempotency_key: None,
        credential_owner: None,
        attribution: None,
        caller: None,
    };
    let request = service.request(grant, Service::mint()?, params)?;
    service.harness().offer(request).await.map_err(refusal)
}

/// The description, with what a session of the given profile would be
/// offered.
pub(crate) async fn describe(
    service: &Service,
    grant: &Grant,
    params: DescribeParams,
) -> Result<CapabilityDescription, ProtocolError> {
    let mut description = capabilities();
    let Some(profile) = params.profile else {
        return Ok(description);
    };
    let offered = offer(service, grant, profile, &params.child_profiles).await?;
    let mut child_profiles = Vec::new();
    for name in &offered.profile.child_profiles {
        // A child profile the request sends is the one a session opened with
        // the same would hold (RUN-13).
        let choice = match params.child_profiles.get(name) {
            Some(sent) => ProfileChoice::Inline(Box::new(sent.clone())),
            None => ProfileChoice::Name(name.clone()),
        };
        let child = offer(service, grant, choice, &params.child_profiles).await?;
        let (_, tools_outside_sandbox) = divided(&child.tools);
        child_profiles.push(ChildProfileDescription {
            name: name.clone(),
            tools: child.tools.iter().map(|tool| tool.name.clone()).collect(),
            tools_outside_sandbox,
            network: (&child.profile.network).into(),
            skills: child.profile.skills.clone(),
            limits: (&child.profile.limits).into(),
            return_schema: child.profile.owes.iter().find_map(|owed| match owed {
                ProfileOwed::Result { schema, .. } => Some(schema.value().clone()),
                ProfileOwed::Receipt { .. } => None,
            }),
        });
    }
    let (tools, tools_outside_sandbox) = divided(&offered.tools);
    description.profile = Some(ProfileDescription {
        tools,
        tools_outside_sandbox,
        child_profiles,
        native_tools: offered.profile.model.native_tools.clone(),
        context_replacement: (&offered.profile.context_replacement).into(),
    });
    Ok(description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_binary_advertises_the_snapshot_that_keeps_a_childs_skill_owner() {
        let description = capabilities();
        let child: harness_records::Snapshot =
            serde_json::from_str(include_str!("../../records/examples/Snapshot.child.json"))
                .unwrap();
        let snapshot = description
            .schemas
            .iter()
            .find(|s| s.name == "Snapshot")
            .unwrap();
        assert!(child.skill_owner.is_some());
        assert_eq!(snapshot.revision, child.schema.revision);
        for provider in ["skills", "fabric"] {
            assert!(description.providers.iter().any(|name| name == provider));
        }
        assert!(description.profile.is_none());
    }
}
