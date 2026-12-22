//! Portable CFC labels and the pinned pure decisions supported by this core.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

#[cfg(any(feature = "serde", test, not(target_arch = "wasm32")))]
use serde::{Deserialize, Serialize};

pub mod clearance;
pub mod decisions;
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
pub use decisions::{
    atom_le, can_access, can_write, is_more_restrictive_cnf, join_confidentiality, join_integrity,
    join_labels, make_principal,
    web_fetch::{PictureRecord, picture_record, stored_picture_evidence},
};
pub use dictionary::{
    KernelFault, LabelClass, LabelDictionary, LabelId, MemoPosition, PrincipalClaim, TimedLabel,
};
pub use factored::{ExchangeUnit, FactoredLabel};
pub use flows::{DeclaredPolicy, FlowVerdict, LabelExpr, UnknownPolicy, check_flows};
// RULING-PENDING(LABEL-102)
#[cfg(not(target_arch = "wasm32"))]
pub use ingest::{
    IngestOrigin, IngestStamp, external_ingest_label, valid_fetch_url, web_page_caveats,
};

/// The caveat that what a web page wrote has not been screened for
/// instructions aimed at a model.
pub const PROMPT_INJECTION: &str =
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened";
/// The caveat that what a web page wrote may steer a model that reads it.
pub const PROMPT_INFLUENCE: &str = "https://commonfabric.org/cfc/concepts/prompt-influence";
/// The prompt caveats of §10.1, which a web page's words carry: material
/// risk unscreened, screened at ingress or for the value, or in its legacy
/// single form, and influence.
pub const WEB_PAGE_CAVEATS: [&str; 5] = [
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk",
    PROMPT_INJECTION,
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-ingress-screened",
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-value-screened",
    PROMPT_INFLUENCE,
];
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
    /// A class of a subject's data, narrowed by its scope (§4.1.2), such as
    /// the person's account data at one site (§13.13.19.2).
    Resource {
        class: String,
        subject: String,
        scope: BTreeMap<String, String>,
    },
    /// A caveat of a kind on content that came from its source (§4.1.2). A
    /// clause of caveats alone answers to an observation policy, not to a
    /// ceiling (§13.13.19.4).
    Caveat {
        kind: String,
        source: CaveatSource,
    },
}

/// What a caveat names as its source (§4.1.2).
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(Deserialize, Serialize)
)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    serde(rename_all = "snake_case")
)]
pub enum CaveatSource {
    /// A web page, named by its site or by the serialization of its origin;
    /// `null` names an address with neither (§13.13.19.1).
    WebPage(String),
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
    /// Transport provenance of the exact bytes a host fetch received
    /// (§5.6.1): the answering host, whether the connection used TLS, and
    /// the fetch implementation's identity where the deployment records one.
    NetworkProvenance {
        host: String,
        tls: bool,
        #[cfg_attr(
            any(feature = "serde", test, not(target_arch = "wasm32")),
            serde(skip_serializing_if = "Option::is_none")
        )]
        code_hash: Option<String>,
    },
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
    /// A declassifier released the value whose digest is `value_digest` to
    /// `site`, on the consent of the capture `intent_id` (CFC §13.13.19.8,
    /// R-declassify). Bound to that value.
    ReleaseDecided {
        declassifier: String,
        site: String,
        intent_id: String,
        value_digest: String,
    },
    /// The harness released the structure of a search's answer, whose
    /// digest is `structure_digest`, to `site`, for `person` (CFC
    /// §13.13.19.8, R-answer). Bound to that structure.
    AnswerReleased {
        person: String,
        site: String,
        intent_id: String,
        structure_digest: String,
    },
    /// The harness released the value whose digest is `value_digest` to the
    /// task of `browsing_scope`, for the stated need whose JSON is `need`,
    /// on the consent of `intent_id`; `basis` is `uninfluenced`, or the
    /// assessor of the need (CFC §13.13.19.13, R-need). Bound to that value.
    NeedReleased {
        need: String,
        browsing_scope: String,
        intent_id: String,
        basis: String,
        value_digest: String,
    },
    /// The text whose digest is `text_digest`, as the model is given it, is
    /// the person's direct command in `conversation`, on the consent of
    /// `intent_id`: the guard of R-fetch-prompt (CFC §18.3.4, WF6). Bound to
    /// that text.
    FetchPromptCovered {
        text_digest: String,
        conversation: String,
        intent_id: String,
    },
    /// The value whose digest is `value_digest`, reduced to `level` by
    /// `by` (`code`, or the agent that reduced it) from what had the digest
    /// `input_digest` (CFC §13.13.19.13, BD32). Bound to that value.
    Generalized {
        level: String,
        by: String,
        input_digest: String,
        value_digest: String,
    },
}

impl IntegrityAtom {
    /// Whether the claim names who wrote exactly this value. Such a claim
    /// belongs to one value: a computed or replaced value does not inherit it.
    pub fn is_authorship(&self) -> bool {
        matches!(self, Self::AuthoredBy { .. } | Self::AuthoredFor { .. })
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

/// Exact facts the caller has authenticated for one access check, and the
/// caveat kinds it admits: none at a sink that checks them, a web page's at
/// a display the person alone reads (WF7) and in code, which a clause of the
/// prompt caveats alone does not restrict (WF8).
pub struct Principal<'a> {
    /// Seconds since the Unix epoch, for comparison with [`Atom::Expires`].
    now: u64,
    facts: &'a [Atom],
    caveats: &'a [String],
}

impl<'a> Principal<'a> {
    /// The same principal admitting caveats of these kinds.
    pub fn admitting(self, caveats: &'a [String]) -> Self {
        Self { caveats, ..self }
    }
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

    fn account_data(site: &str) -> Atom {
        Atom::Resource {
            class: "web-account-data".into(),
            subject: "did:key:ada".into(),
            scope: [("site".to_string(), site.to_string())].into(),
        }
    }

    #[test]
    fn a_resource_alternative_is_within_a_ceiling_that_holds_it_for_that_site_only() {
        let label = Label {
            confidentiality: vec![vec![
                disclosure("did:key:ada"),
                account_data("https://shop.example"),
            ]],
            integrity: vec![],
        };
        let ceiling = |site: &str| Label {
            confidentiality: vec![vec![account_data(site)]],
            integrity: vec![],
        };
        assert!(within_ceiling(&label, &ceiling("https://shop.example")));
        assert!(!within_ceiling(&label, &ceiling("https://bank.example")));
        assert!(can_access(
            &make_principal(0, &[account_data("https://shop.example")]),
            &label
        ));
        assert!(!can_access(
            &make_principal(0, &[account_data("https://bank.example")]),
            &label
        ));
    }

    #[test]
    fn a_caveat_names_its_source_page_and_round_trips_as_json() {
        let caveat = Atom::Caveat {
            kind: "https://commonfabric.org/cfc/concepts/prompt-influence".into(),
            source: CaveatSource::WebPage("https://shop.example".into()),
        };
        let json = serde_json::to_value(&caveat).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"caveat": {
                "kind": "https://commonfabric.org/cfc/concepts/prompt-influence",
                "source": {"web_page": "https://shop.example"},
            }})
        );
        assert_eq!(serde_json::from_value::<Atom>(json).unwrap(), caveat);
        let other = Atom::Caveat {
            kind: "https://commonfabric.org/cfc/concepts/prompt-influence".into(),
            source: CaveatSource::WebPage("https://bank.example".into()),
        };
        assert_ne!(caveat, other);
    }
}
