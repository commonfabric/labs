//! Authenticated publication evidence under a single live endorsement.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_kernel::{succession::*, trusted::Endorsement};

const ON: SuccessionSettings = SuccessionSettings {
    successor_trust: true,
};
const OWNER: OwnerStatement = OwnerStatement {
    issuer: [1; 32],
    space: [2; 32],
};
const INSTALLED: FollowInstallation = FollowInstallation {
    space: OWNER.space,
    source_space: [3; 32],
    publisher: [4; 32],
    lineage: [5; 32],
};
const HOP: SuccessionLink = SuccessionLink {
    issuer: INSTALLED.publisher,
    lineage: INSTALLED.lineage,
    from_plan: [6; 32],
    to_plan: [7; 32],
};

fn root() -> PlanStatement<'static> {
    PlanStatement {
        lineage: HOP.lineage,
        endorsement: Endorsement {
            issuer: OWNER.issuer,
            plan_hash: HOP.from_plan,
            succession_signers: &[],
            revoked: false,
        },
    }
}

fn release(installed: Option<FollowInstallation>) -> Evidence {
    Evidence::Release {
        link: HOP,
        source_space: INSTALLED.source_space,
        installed,
    }
}

fn map() -> Evidence {
    Evidence::Replacement {
        link: HOP,
        source_space: INSTALLED.source_space,
        installed: Some(INSTALLED),
        replacement_lineage: [8; 32],
    }
}

#[test]
fn only_the_local_owners_statements_gain_the_installed_publisher() {
    let holds = |owner, installed| {
        plan_matches_evidence(
            &root(),
            owner,
            HOP.lineage,
            HOP.to_plan,
            [release(installed)],
            ON,
        )
    };
    assert!(holds(Some(OWNER), Some(INSTALLED)));
    assert!(!holds(None, Some(INSTALLED)));
    assert!(!holds(Some(OWNER), None));
    assert!(!holds(
        Some(OwnerStatement {
            issuer: [99; 32],
            ..OWNER
        }),
        Some(INSTALLED)
    ));
    for wrong in [
        FollowInstallation {
            space: [99; 32],
            ..INSTALLED
        },
        FollowInstallation {
            source_space: [99; 32],
            ..INSTALLED
        },
        FollowInstallation {
            publisher: [99; 32],
            ..INSTALLED
        },
        FollowInstallation {
            lineage: [99; 32],
            ..INSTALLED
        },
    ] {
        assert!(!holds(Some(OWNER), Some(wrong)));
    }
}

#[test]
fn strict_and_revoked_roots_refuse_both_kinds_even_with_a_delegate() {
    for (proof, lineage) in [(release(Some(INSTALLED)), HOP.lineage), (map(), [8; 32])] {
        let mut statement = root();
        let delegates = [INSTALLED.publisher];
        statement.endorsement.succession_signers = &delegates;
        assert!(!plan_matches_evidence(
            &statement,
            Some(OWNER),
            lineage,
            HOP.to_plan,
            [proof],
            Default::default()
        ));
        assert!(plan_matches_evidence(
            &statement,
            None,
            lineage,
            HOP.to_plan,
            [proof],
            ON
        ));
        statement.endorsement.revoked = true;
        assert!(!plan_matches_evidence(
            &statement,
            Some(OWNER),
            lineage,
            HOP.to_plan,
            [proof],
            ON
        ));
    }
}

#[test]
fn only_a_map_changes_lineage_and_later_hops_still_need_authority() {
    let holds = |links| plan_matches_evidence(&root(), Some(OWNER), [8; 32], [9; 32], links, ON);
    let hop = SuccessionLink {
        issuer: OWNER.issuer,
        lineage: [8; 32],
        from_plan: HOP.to_plan,
        to_plan: [9; 32],
    };
    assert!(holds([Evidence::Direct(hop), map()]));
    assert!(!holds([Evidence::Direct(hop), release(Some(INSTALLED))]));
    assert!(!holds([
        map(),
        Evidence::Direct(SuccessionLink {
            issuer: INSTALLED.publisher,
            ..hop
        })
    ]));
    assert!(!holds([
        map(),
        Evidence::Direct(SuccessionLink {
            lineage: HOP.lineage,
            ..hop
        })
    ]));
}

#[test]
fn trusted_review_uses_the_same_map_and_setting() {
    use commonfabric_core_kernel::trusted::{
        PlanTrust, SessionCrypto, SuccessionEvidence, Values, VerifiedSigner,
    };
    struct Host;
    impl SessionCrypto for Host {
        fn verify_principal(&self, _: &[u8; 32], _: &[u8], _: &[u8], _: &[u8]) -> bool {
            unreachable!()
        }
        fn decode(&self, _: &str) -> Option<commonfabric_core_kernel::trusted::Evidence> {
            unreachable!()
        }
        fn disclosure_digest(&self, _: &Values) -> String {
            unreachable!()
        }
    }
    impl SuccessionEvidence for Host {
        fn verified_signers(
            &self,
            _: &dyn SessionCrypto,
            _: [u8; 32],
            _: [u8; 32],
        ) -> Option<Vec<VerifiedSigner>> {
            None
        }
        fn verified_publication(
            &self,
            _: &dyn SessionCrypto,
            _: &Endorsement<'_>,
            _: [u8; 32],
        ) -> Option<PublicationPath> {
            Some(PublicationPath {
                lineage: HOP.lineage,
                candidate_lineage: [8; 32],
                owner: Some(OWNER),
                links: vec![map()],
            })
        }
    }
    for successor_trust in [false, true] {
        let trust = PlanTrust {
            successor_trust,
            endorsements: &[root().endorsement],
            succession: Some(&Host),
        };
        assert_eq!(trust.endorses(&Host, HOP.to_plan), successor_trust);
    }
}
