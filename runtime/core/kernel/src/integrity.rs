//! Resolved atom patterns and verified derivations for integrity floors.

#[cfg(any(feature = "serde", test))]
use serde::Deserialize;

use crate::{Atom, ExternalIngest, IngestKind, IntegrityAtom, RuntimeEnvironment};

/// An integrity requirement after the caller has resolved any policy variables.
/// A missing field imposes no pattern constraint on that field.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(
    any(feature = "serde", test),
    serde(rename_all = "snake_case", deny_unknown_fields)
)]
pub enum IntegrityPattern {
    PolicyCertified {
        policy_id: Option<String>,
        enforcer: Option<Atom>,
    },
    AuthoredBy {
        sender: Option<String>,
        message_id: Option<String>,
    },
    ExternalIngest {
        channel: Option<String>,
        audience: Option<String>,
        kind: Option<IngestKind>,
        pinned_source: Option<PinnedSourcePattern>,
        received_at: Option<String>,
        value_digest: Option<String>,
    },
    RuntimeImage {
        image_hash: Option<String>,
    },
    Concept {
        uri: String,
    },
    RepresentsPrincipal {
        subject: String,
    },
    /// RULING-PENDING(LABEL-112) `principal` wrote the value, or a delegate
    /// wrote it for them. Direct authorship is the stronger claim, so
    /// `AuthoredBy` satisfies this pattern and `AuthoredFor` does not satisfy
    /// a pattern for `AuthoredBy`.
    AuthoredFor {
        principal: String,
    },
}

/// Field constraints on a pinned fetch source.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(any(feature = "serde", test), serde(deny_unknown_fields))]
pub struct PinnedSourcePattern {
    pub url: Option<String>,
    pub commit_sha: Option<String>,
}

/// A claim reached by an exchange rule or the acting principal's trust closure.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(
    any(feature = "serde", test),
    serde(rename_all = "snake_case", deny_unknown_fields)
)]
pub enum DerivedIntegrity {
    Atom(IntegrityAtom),
    Concept(String),
}

/// One verified derivation from an exact, carried witness.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "serde", test), derive(Deserialize))]
#[cfg_attr(any(feature = "serde", test), serde(deny_unknown_fields))]
pub struct IntegrityDerivation {
    pub witness: IntegrityAtom,
    pub conclusion: DerivedIntegrity,
}

/// Verified variable assignments and the evidence context shared by one check.
pub struct IntegrityCheck<'a, T> {
    pub bindings: &'a [(&'a str, T)],
    pub env: IntegrityMatchEnv<'a>,
}

/// Verified operation context for floor matching.
#[derive(Clone, Copy, Debug, Default)]
pub struct IntegrityMatchEnv<'a> {
    /// Closure results for the acting principal from the current snapshots.
    pub derivations: &'a [IntegrityDerivation],
    /// Digest verified for the current value by the caller.
    pub value_digest: Option<&'a str>,
}

impl IntegrityMatchEnv<'_> {
    pub(crate) fn matches(&self, pattern: &IntegrityPattern, witness: &IntegrityAtom) -> bool {
        if !self.is_bound_to_value(witness) {
            return false;
        }
        pattern.matches(witness)
            || self.derivations.iter().any(|derivation| {
                derivation.witness == *witness
                    && match (&derivation.conclusion, pattern) {
                        (DerivedIntegrity::Atom(atom), _) => {
                            self.is_bound_to_value(atom) && pattern.matches(atom)
                        }
                        (DerivedIntegrity::Concept(actual), IntegrityPattern::Concept { uri }) => {
                            !uri.is_empty() && actual == uri
                        }
                        (DerivedIntegrity::Concept(_), _) => false,
                    }
            })
    }

    fn is_bound_to_value(&self, atom: &IntegrityAtom) -> bool {
        match atom {
            IntegrityAtom::ExternalIngest(
                ExternalIngest::Channel { value_digest, .. }
                | ExternalIngest::Fetch { value_digest, .. }
                // RULING-PENDING(LABEL-102)
                | ExternalIngest::UrlFetch { value_digest, .. }
                | ExternalIngest::Tool { value_digest, .. },
            ) => !value_digest.is_empty() && self.value_digest == Some(value_digest.as_str()),
            _ => true,
        }
    }
}

/// Tests one label against the declared floor in §8.12.4.1.
pub fn integrity_satisfies_floor(
    integrity: &[IntegrityAtom],
    required: &[IntegrityPattern],
    env: &IntegrityMatchEnv<'_>,
) -> bool {
    required.iter().all(|pattern| {
        integrity
            .iter()
            .any(|witness| env.matches(pattern, witness))
    })
}

impl IntegrityPattern {
    pub(crate) fn matches(&self, witness: &IntegrityAtom) -> bool {
        match (self, witness) {
            (
                Self::RepresentsPrincipal { subject },
                IntegrityAtom::RepresentsPrincipal { subject: actual },
            ) => subject == actual,
            (
                Self::PolicyCertified {
                    policy_id,
                    enforcer,
                },
                IntegrityAtom::PolicyCertified {
                    policy_id: actual_policy,
                    enforcer: actual_enforcer,
                },
            ) => {
                accepts(policy_id, Some(actual_policy))
                    && enforcer.as_ref().is_none_or(|pattern| {
                        actual_enforcer
                            .as_ref()
                            .is_some_and(|actual| enforcer_matches(pattern, actual))
                    })
            }
            (
                Self::AuthoredBy { sender, message_id },
                IntegrityAtom::AuthoredBy {
                    sender: actual_sender,
                    message_id: actual_message,
                },
            ) => {
                accepts(sender, Some(actual_sender)) && accepts(message_id, actual_message.as_ref())
            }
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/160
            // RULING-PENDING(LABEL-112)
            (
                Self::AuthoredFor { principal },
                IntegrityAtom::AuthoredBy { sender: actual, .. }
                | IntegrityAtom::AuthoredFor {
                    principal: actual, ..
                },
            ) => principal == actual,
            (
                Self::RuntimeImage { image_hash },
                IntegrityAtom::RuntimeImage { image_hash: actual },
            ) => accepts(image_hash, Some(actual)),
            (
                Self::ExternalIngest {
                    channel,
                    audience,
                    kind,
                    pinned_source,
                    received_at,
                    value_digest,
                },
                IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                    channel: actual_channel,
                    audience: actual_audience,
                    received_at: actual_time,
                    value_digest: actual_digest,
                }),
            ) => {
                kind.is_none()
                    && pinned_source.is_none()
                    && accepts(channel, Some(actual_channel))
                    && accepts(audience, Some(actual_audience))
                    && accepts(received_at, Some(actual_time))
                    && accepts(value_digest, Some(actual_digest))
            }
            (
                Self::ExternalIngest {
                    channel,
                    audience,
                    kind,
                    pinned_source,
                    received_at,
                    value_digest,
                },
                IntegrityAtom::ExternalIngest(ExternalIngest::Fetch {
                    kind: actual_kind,
                    pinned_source: actual_source,
                    received_at: actual_time,
                    value_digest: actual_digest,
                }),
            ) => {
                channel.is_none()
                    && audience.is_none()
                    && accepts(kind, Some(actual_kind))
                    && pinned_source.as_ref().is_none_or(|source| {
                        accepts(&source.url, Some(&actual_source.url))
                            && accepts(&source.commit_sha, Some(&actual_source.commit_sha))
                    })
                    && accepts(received_at, Some(actual_time))
                    && accepts(value_digest, Some(actual_digest))
            }
            // RULING-PENDING(LABEL-102) Only the shared receipt fields can
            // satisfy an existing pattern for a URL or tool observation.
            (
                Self::ExternalIngest {
                    channel: None,
                    audience: None,
                    kind: None,
                    pinned_source: None,
                    received_at,
                    value_digest,
                },
                IntegrityAtom::ExternalIngest(
                    ExternalIngest::UrlFetch {
                        received_at: time,
                        value_digest: digest,
                        ..
                    }
                    | ExternalIngest::Tool {
                        received_at: time,
                        value_digest: digest,
                        ..
                    },
                ),
            ) => accepts(received_at, Some(time)) && accepts(value_digest, Some(digest)),
            _ => false,
        }
    }
}

/// Matches the specified fields of a resolved enforcer pattern (§4.3.3).
fn enforcer_matches(pattern: &Atom, actual: &Atom) -> bool {
    let (
        Atom::Runtime {
            environment: pattern,
        },
        Atom::Runtime {
            environment: actual,
        },
    ) = (pattern, actual)
    else {
        return pattern == actual;
    };

    match (pattern, actual) {
        (
            RuntimeEnvironment::Local {
                device_id,
                platform,
                app_id,
                attestation,
            },
            RuntimeEnvironment::Local {
                device_id: actual_device,
                platform: actual_platform,
                app_id: actual_app,
                attestation: actual_attestation,
            },
        ) => {
            device_id == actual_device
                && accepts(platform, actual_platform.as_ref())
                && accepts(app_id, actual_app.as_ref())
                && accepts(attestation, actual_attestation.as_ref())
        }
        (
            RuntimeEnvironment::Server {
                operator,
                image_hash,
                attestation,
            },
            RuntimeEnvironment::Server {
                operator: actual_operator,
                image_hash: actual_image,
                attestation: actual_attestation,
            },
        ) => {
            operator == actual_operator
                && accepts(image_hash, actual_image.as_ref())
                && accepts(attestation, actual_attestation.as_ref())
        }
        // Confidential environments specify every field.
        _ => pattern == actual,
    }
}

fn accepts<T: Eq>(required: &Option<T>, actual: Option<&T>) -> bool {
    required
        .as_ref()
        .is_none_or(|required| Some(required) == actual)
}
