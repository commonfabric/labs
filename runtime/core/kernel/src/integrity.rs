//! Resolved atom patterns and verified derivations for integrity floors.

use serde::Deserialize;

use crate::decisions::verify_required_integrity_coherent;
use crate::{Atom, ExternalIngest, IngestKind, IntegrityAtom};

/// An integrity requirement after the caller has resolved any policy variables.
/// A missing field accepts any value of that field.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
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
}

/// Field constraints on a pinned fetch source.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct PinnedSourcePattern {
    pub url: Option<String>,
    pub commit_sha: Option<String>,
}

/// A claim reached by an exchange rule or the acting principal's trust closure.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DerivedIntegrity {
    Atom(IntegrityAtom),
    Concept(String),
}

/// One verified derivation from an exact, carried witness.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IntegrityDerivation {
    pub witness: IntegrityAtom,
    pub conclusion: DerivedIntegrity,
}

/// Precomputed derivations verified for this operation and its acting
/// principal. The caller supplies closure results from the current snapshots.
#[derive(Clone, Copy, Debug, Default)]
pub struct IntegrityMatchEnv<'a> {
    pub derivations: &'a [IntegrityDerivation],
}

impl IntegrityMatchEnv<'_> {
    pub(crate) fn matches(&self, pattern: &IntegrityPattern, witness: &IntegrityAtom) -> bool {
        pattern.matches(witness)
            || self.derivations.iter().any(|derivation| {
                derivation.witness == *witness
                    && match (&derivation.conclusion, pattern) {
                        (DerivedIntegrity::Atom(atom), _) => pattern.matches(atom),
                        (DerivedIntegrity::Concept(actual), IntegrityPattern::Concept { uri }) => {
                            !uri.is_empty() && actual == uri
                        }
                        (DerivedIntegrity::Concept(_), _) => false,
                    }
            })
    }
}

/// Tests one label against the declared floor in §8.12.4.1.
pub fn integrity_satisfies_floor(
    integrity: &[IntegrityAtom],
    required: &[IntegrityPattern],
    env: &IntegrityMatchEnv<'_>,
) -> bool {
    verify_required_integrity_coherent(required, &[integrity], env)
}

impl IntegrityPattern {
    fn matches(&self, witness: &IntegrityAtom) -> bool {
        match (self, witness) {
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
                    && accepts(enforcer, actual_enforcer.as_ref())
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
            _ => false,
        }
    }
}

fn accepts<T: Eq>(required: &Option<T>, actual: Option<&T>) -> bool {
    required
        .as_ref()
        .is_none_or(|required| Some(required) == actual)
}
