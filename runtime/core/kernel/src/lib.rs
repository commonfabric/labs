//! Portable CFC labels and the pinned pure decisions supported by this core.

#![forbid(unsafe_code)]

#[cfg(any(feature = "serde", test, not(target_arch = "wasm32")))]
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};

pub mod clearance;
mod command;
pub mod decisions;
mod denied;
pub mod dictionary;
mod exchange;
pub use exchange::*;
mod factored;
pub mod flows;
#[cfg(any(target_arch = "wasm32", test))]
pub mod index;
#[cfg(not(target_arch = "wasm32"))]
mod ingest;
mod integrity;
pub mod links;
#[cfg(any(target_arch = "wasm32", test))]
mod order;
#[cfg(not(target_arch = "wasm32"))]
mod prompt_slot;
pub mod ref_writes;
use ref_writes::Writer;
pub mod succession;
pub mod text;
pub mod trusted;

pub use clearance::Clearance;
pub use command::CommandCapture;
pub use decisions::{
    atom_le, can_access, can_write, is_more_restrictive_cnf, join_confidentiality, join_integrity,
    join_labels, make_principal,
};
pub use denied::{Access, Check, Checked, Denied};
pub use dictionary::{
    KernelFault, LabelClass, LabelDictionary, LabelId, MemoPosition, PrincipalClaim, TimedLabel,
};
pub use factored::{ExchangeUnit, FactoredLabel};
pub use flows::{DeclaredPolicy, FlowVerdict, LabelExpr, UnknownPolicy, check_flows};
// RULING-PENDING(LABEL-102)
#[cfg(not(target_arch = "wasm32"))]
pub use ingest::{IngestOrigin, IngestStamp, external_ingest_label, valid_fetch_url};
pub use integrity::{
    DerivedIntegrity, IntegrityCheck, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern,
    PinnedSourcePattern, integrity_satisfies_floor,
};
// RULING-PENDING(LABEL-101)
#[cfg(not(target_arch = "wasm32"))]
pub use prompt_slot::{
    PromptSlotBound, PromptSlotInfluence, PromptSlotRole, verify_prompt_slot_bound,
};

/// Canonicalizes a set of label components under its derived order.
fn sort_unique<T: Ord>(values: &mut Vec<T>) {
    #[cfg(target_arch = "wasm32")]
    order::sort(values);
    #[cfg(not(target_arch = "wasm32"))]
    values.sort_unstable();
    values.dedup();
}

/// Confidentiality atoms, principal facts and opaque client commitments.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(rename_all = "snake_case")
)]
pub enum Atom {
    User(String),
    Service(String),
    DisplayableToUser(String),
    /// The last second of access, counted from the Unix epoch.
    Expires(u64),
    Ttl(u64),
    ModulePolicy(Box<PolicyRef>),
    SpaceReader {
        space: [u8; 32],
        principal: String,
    },
    CustodySeal,
    Runtime {
        environment: RuntimeEnvironment,
    },
    /// Opaque commitment supplied by the releasing host (CLIENT-89).
    Redacted {
        digest: [u8; 32],
    },
    /// Whoever a list names at the time of the read.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/174
    Group(Box<Group>),
    /// The lists that name `principal`, looked up for one read. It is a fact
    /// about a reader and never part of a label.
    #[cfg_attr(any(feature = "serde", test, not(target_arch = "wasm32")), serde(skip))]
    InGroups {
        principal: String,
        groups: Arc<BTreeSet<Group>>,
    },
}

/// A list of people that is an input of an instance. A handler can change it in the
/// field of the instance's shared state that has the same name.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(deny_unknown_fields)
)]
pub struct Group {
    pub space: [u8; 32],
    pub instance: [u8; 32],

    /// The numbers of the input and of the relation and field where it is stored.
    /// They stay when a name changes.
    pub input: u32,
    pub relation: u32,
    pub field: u32,
}

/// Standard runtime principal environments from §4.1.2.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum RuntimeEnvironment {
    Local {
        device_id: String,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        platform: Option<String>,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        app_id: Option<String>,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        attestation: Option<String>,
    },
    Confidential {
        tee: String,
        provider: String,
        image_hash: String,
        attestation: String,
    },
    Server {
        operator: String,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        image_hash: Option<String>,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        attestation: Option<String>,
    },
}

/// A disjunction of alternatives.
pub type Clause = Vec<Atom>;

/// A conjunction of clauses.
pub type Confidentiality = Vec<Clause>;

/// Integrity witnesses supported by the current kernel.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(rename_all = "snake_case", deny_unknown_fields)
)]
pub enum IntegrityAtom {
    TransformedBy(TransformedBy),
    PolicyCertified {
        policy_id: String,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        enforcer: Option<Atom>,
    },
    AuthoredBy {
        sender: String,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        message_id: Option<String>,
    },
    ExternalIngest(ExternalIngest),
    /// Environment provenance from a measured runtime image.
    RuntimeImage {
        image_hash: String,
    },
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/75
    RepresentsPrincipal {
        subject: String,
    },
    /// `delegate` wrote the value in a session that
    /// acts for `principal`. It never satisfies a requirement for `AuthoredBy`.
    AuthoredFor {
        principal: String,
        delegate: String,
    },
    /// RULING-PENDING(LABEL-101) Provenance for one prompt invocation.
    #[cfg(not(target_arch = "wasm32"))]
    PromptSlotInfluence(Box<PromptSlotInfluence>),
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/169
    /// A person gave exactly this text by a press.
    PromptSlotBound(Box<CommandCapture>),
}

impl IntegrityAtom {
    /// Whether the claim names who wrote exactly this value. Such a claim
    /// belongs to one value: a computed or replaced value does not inherit it.
    pub fn is_authorship(&self) -> bool {
        matches!(self, Self::AuthoredBy { .. } | Self::AuthoredFor { .. })
    }

    /// Whether the claim is about exactly this value, so that an unchanged copy
    /// keeps it and a computed or replaced value does not inherit it.
    pub fn is_of_one_value(&self) -> bool {
        self.is_authorship() || matches!(self, Self::PromptSlotBound(_))
    }
}

/// Trusted admission evidence for the exact bytes named by `value_digest`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(untagged, deny_unknown_fields)
)]
pub enum ExternalIngest {
    Channel {
        channel: String,
        audience: String,
        received_at: String,
        value_digest: String,
    },
    Fetch {
        kind: IngestKind,
        pinned_source: PinnedSource,
        received_at: String,
        value_digest: String,
    },
    // RULING-PENDING(LABEL-102) Neither form asserts an immutable revision.
    UrlFetch {
        url: String,
        final_url: String,
        received_at: String,
        value_digest: String,
    },
    Tool {
        skill: String,
        endpoint: String,
        audience: String,
        received_at: String,
        value_digest: String,
    },
}

/// The discriminator on a pinned fetch receipt.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(rename_all = "snake_case")
)]
pub enum IngestKind {
    Fetch,
}

/// The exact source revision observed by a fetch boundary.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(deny_unknown_fields)
)]
pub struct PinnedSource {
    pub url: String,
    pub commit_sha: String,
}

/// A confidentiality conjunction and a set of integrity witnesses.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(deny_unknown_fields)
)]
pub struct Label {
    pub confidentiality: Confidentiality,
    pub integrity: Vec<IntegrityAtom>,
}

/// Exact facts the caller has authenticated for one access check.
pub struct Principal<'a> {
    /// Seconds since the Unix epoch, for comparison with [`Atom::Expires`].
    now: u64,
    facts: &'a [Atom],
}

/// Checks whether `label`'s confidentiality is within `ceiling`, meaning
/// every reader permitted by `ceiling` is also permitted by `label`.
pub fn within_ceiling(label: &Label, ceiling: &Label) -> bool {
    is_more_restrictive_cnf(&label.confidentiality, &ceiling.confidentiality)
}

#[cfg(test)]
mod vectors;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decisions::verify_required_integrity_coherent;

    #[test]
    fn whoever_a_list_names_reads_what_is_for_the_list() {
        let group = Group {
            space: [1; 32],
            instance: [2; 32],
            input: 3,
            relation: 4,
            field: 5,
        };
        let named = |principal: &str, groups: &[Group]| Atom::InGroups {
            principal: principal.into(),
            groups: Arc::new(groups.iter().copied().collect()),
        };
        let user = |name: &str| Atom::User(name.into());
        let label = |clause: Clause| Label {
            confidentiality: vec![clause],
            ..Default::default()
        };
        let team = label(vec![Atom::Group(group.into())]);
        let ada_or_team = label(vec![user("ada"), Atom::Group(group.into())]);
        let reads = |facts: &[Atom], label| can_access(&make_principal(0, facts), label);

        assert!(reads(&[user("bea"), named("bea", &[group])], &team));
        assert!(!reads(&[user("bea")], &team));
        // The fact is about Bea, and Cy has no name on the list.
        assert!(!reads(&[user("cy"), named("bea", &[group])], &team));
        for other in [
            Group {
                space: [9; 32],
                ..group
            },
            Group {
                instance: [9; 32],
                ..group
            },
            Group { input: 9, ..group },
            Group {
                relation: 9,
                ..group
            },
            Group { field: 9, ..group },
        ] {
            assert!(!reads(&[user("bea"), named("bea", &[other])], &team));
        }
        // Whoever else the clause names does not need the list.
        assert!(reads(&[user("ada")], &ada_or_team));
        assert!(reads(&[user("ada"), named("ada", &[])], &ada_or_team));
        // A fact is not a reader that a label can name.
        let fact = named("bea", &[group]);
        assert!(!reads(&[user("bea"), fact.clone()], &label(vec![fact])));
    }

    #[test]
    fn writer_reauthorization_preserves_field_and_symbol_gestures() {
        use decisions::{WriterRequirement as W, reauthorize_writers as accepts};
        let post = W {
            symbol: 1,
            gesture: true,
        };
        let bare = W {
            gesture: false,
            ..post
        };
        let remove = W {
            symbol: 2,
            gesture: true,
        };
        let rotate = W {
            symbol: 3,
            gesture: false,
        };
        assert!(!accepts(&[], &[post]));
        assert!(!accepts(&[post], &[]));
        assert!(accepts(&[post], &[post, remove]));
        assert!(accepts(&[post, remove], &[remove]));
        assert!(!accepts(&[post], &[post, rotate]));
        assert!(!accepts(&[post, rotate], &[bare]));
        assert!(accepts(&[post, rotate], &[post, remove, rotate]));
        assert!(accepts(&[post, bare], &[bare]));
    }

    fn disclosure(actor: &str) -> Atom {
        Atom::User(actor.into())
    }

    #[test]
    fn disjunctive_expiry_is_invalid_even_for_a_named_reader() {
        let label = Label {
            confidentiality: vec![vec![disclosure("ada"), Atom::Expires(10)]],
            integrity: vec![],
        };
        for time in [9, 10, 11] {
            assert!(!can_access(
                &make_principal(time, &[disclosure("ada")]),
                &label
            ));
        }
    }

    #[test]
    fn requires_an_alternative_from_every_clause_including_expiry() {
        let a = disclosure("ada");
        let b = disclosure("bea");
        let label = Label {
            confidentiality: vec![vec![a.clone(), b.clone()], vec![Atom::Expires(30)]],
            integrity: vec![],
        };
        assert!(can_access(&make_principal(30, &[a]), &label));
        assert!(can_access(
            &make_principal(29, std::slice::from_ref(&b)),
            &label
        ));
        assert!(!can_access(&make_principal(31, &[b]), &label));
        assert!(!can_access(&make_principal(1, &[]), &label));
        assert!(!can_access(
            &make_principal(1, &[Atom::Ttl(90)]),
            &Label {
                confidentiality: vec![vec![Atom::Ttl(90)]],
                integrity: vec![]
            }
        ));
        assert!(!can_access(
            &make_principal(1, &[]),
            &Label {
                confidentiality: vec![vec![]],
                integrity: vec![]
            }
        ));
    }

    #[test]
    fn joins_confidential_alternatives_and_only_shared_hereditary_evidence() {
        let shared = IntegrityAtom::PolicyCertified {
            policy_id: "safety".into(),
            enforcer: None,
        };
        let direct = IntegrityAtom::AuthoredBy {
            sender: "ada".into(),
            message_id: None,
        };
        let a = Label {
            confidentiality: vec![vec![disclosure("ada"), disclosure("bea")]],
            integrity: vec![shared.clone(), direct.clone()],
        };
        let b = Label {
            confidentiality: vec![vec![disclosure("bea")]],
            integrity: vec![shared.clone(), direct],
        };
        let joined = join_labels(&a, &b);
        assert_eq!(
            joined.confidentiality,
            [a.confidentiality.clone(), b.confidentiality.clone()].concat()
        );
        assert_eq!(joined.integrity, vec![shared]);
        assert!(!can_access(
            &make_principal(0, &[disclosure("ada")]),
            &joined
        ));
        assert!(can_access(
            &make_principal(0, &[disclosure("bea")]),
            &joined
        ));
    }

    #[test]
    fn tighter_clauses_and_expiry_flow_in_only_one_direction() {
        let alternatives = vec![
            vec![disclosure("ada"), disclosure("bea")],
            vec![Atom::Expires(30)],
        ];
        let restricted = vec![vec![disclosure("bea")], vec![Atom::Expires(20)]];
        assert!(is_more_restrictive_cnf(&alternatives, &restricted));
        assert!(!is_more_restrictive_cnf(&restricted, &alternatives));
        assert!(is_more_restrictive_cnf(&[], &restricted));
        assert!(!is_more_restrictive_cnf(&restricted, &[]));
        assert!(!is_more_restrictive_cnf(
            &restricted,
            &[vec![disclosure("ada")]]
        ));

        let public = Label::default();
        let broad = Label {
            confidentiality: alternatives,
            integrity: vec![],
        };
        let tight = Label {
            confidentiality: restricted,
            integrity: vec![],
        };
        assert!(within_ceiling(&public, &tight));
        assert!(within_ceiling(&broad, &tight));
        assert!(!within_ceiling(&tight, &broad));
        assert!(!within_ceiling(&tight, &public));
    }

    fn check<'a>(bindings: &'a [(&'a str, &'a str)]) -> IntegrityCheck<'a, &'a str> {
        IntegrityCheck {
            bindings,
            env: IntegrityMatchEnv::default(),
        }
    }

    #[test]
    fn coherence_requires_a_digest_bound_witness_for_a_derived_claim() {
        let witness = IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
            channel: "channel".into(),
            audience: "reader".into(),
            received_at: "now".into(),
            value_digest: "expected".into(),
        });
        let derivations = [IntegrityDerivation {
            witness: witness.clone(),
            conclusion: DerivedIntegrity::Concept("trusted".into()),
        }];
        let required = [IntegrityPattern::Concept {
            uri: "trusted".into(),
        }];
        let value = [witness];
        for digest in [None, Some("wrong"), Some("expected")] {
            let mut context = check(&[]);
            context.env = IntegrityMatchEnv {
                derivations: &derivations,
                value_digest: digest,
            };
            assert_eq!(
                verify_required_integrity_coherent(&required, &[&value, &value], &context),
                digest == Some("expected")
            );
        }
    }

    #[test]
    fn rejects_conflicting_bindings_before_checking_consumed_labels() {
        let agreeing = [("owner", "alice"), ("owner", "alice")];
        let conflicting = [("owner", "alice"), ("owner", "bob")];
        assert!(verify_required_integrity_coherent(
            &[],
            &[],
            &check(&agreeing)
        ));
        assert!(!verify_required_integrity_coherent(
            &[],
            &[],
            &check(&conflicting)
        ));
    }

    #[test]
    fn direct_authorship_ranks_above_writing_for_a_principal() {
        let by = |sender: &str| IntegrityAtom::AuthoredBy {
            sender: sender.into(),
            message_id: None,
        };
        let written_for = |principal: &str| IntegrityAtom::AuthoredFor {
            principal: principal.into(),
            delegate: "agent".into(),
        };
        let direct = IntegrityPattern::AuthoredBy {
            sender: Some("alice".into()),
            message_id: None,
        };
        let any_direct = IntegrityPattern::AuthoredBy {
            sender: None,
            message_id: None,
        };
        let either = IntegrityPattern::AuthoredFor {
            principal: "alice".into(),
        };
        for (evidence, pattern, expected) in [
            (by("alice"), &direct, true),
            (by("alice"), &either, true),
            (written_for("alice"), &either, true),
            (written_for("alice"), &direct, false),
            (written_for("alice"), &any_direct, false),
            (by("bob"), &either, false),
            (written_for("bob"), &either, false),
            // The delegate's own name satisfies nothing.
            (by("agent"), &either, false),
        ] {
            assert_eq!(
                integrity_satisfies_floor(
                    std::slice::from_ref(&evidence),
                    std::slice::from_ref(pattern),
                    &Default::default(),
                ),
                expected,
                "{evidence:?} {pattern:?}"
            );
        }
        // A value computed from the text is not what the delegate wrote.
        let evidence = [written_for("alice")];
        assert!(join_integrity(&evidence, &evidence).is_empty());
    }

    #[test]
    fn requires_a_shared_carried_witness_for_each_pattern() {
        let alice = [IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: Some("m1".into()),
        }];
        let later = [IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: Some("m2".into()),
        }];
        let required = [IntegrityPattern::AuthoredBy {
            sender: Some("alice".into()),
            message_id: None,
        }];
        let bindings: [(&str, &str); 0] = [];
        assert!(verify_required_integrity_coherent(
            &required,
            &[&alice, &alice],
            &check(&bindings)
        ));
        assert!(!verify_required_integrity_coherent(
            &required,
            &[&alice, &later],
            &check(&bindings)
        ));
        assert!(!verify_required_integrity_coherent(
            &required,
            &[],
            &check(&bindings)
        ));
    }
}
