//! Exercises the LIFE-62 records and RULING-PENDING(LABEL-97) through
//! the native review boundary with real Ed25519 signatures.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use commonfabric_core_ir::plan::{LineageId, PlanHash, SuccessionStatement};
use commonfabric_core_kernel::trusted::*;
use commonfabric_core_verify::succession::{PlanSource, SuccessionChain, SuccessionError::*};

type Key = [u8; 32];

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").unwrap();
        s
    })
}

// Crypto belongs to the host. Use the repository's Deno runtime as an
// independent Ed25519 implementation without linking it into the core.
fn ed25519(key: Key, message: &[u8], signature: Option<&[u8; 64]>) -> Vec<u8> {
    let output = std::process::Command::new("deno")
        .args(["eval", "--no-config", r#"
            import { createPrivateKey, createPublicKey, sign, verify } from "node:crypto";
            const [key, message, signature] = Deno.args.map(s => Uint8Array.fromHex(s));
            const der = (prefix) => ({ format: "der", key: Uint8Array.fromHex(prefix + key.toHex()) });
            if (signature.length) {
                const pub = createPublicKey({ ...der("302a300506032b6570032100"), type: "spki" });
                Deno.stdout.writeSync(Uint8Array.of(verify(null, message, pub, signature)));
            } else {
                const priv = createPrivateKey({ ...der("302e020100300506032b657004220420"), type: "pkcs8" });
                Deno.stdout.writeSync(message.length ? sign(null, message, priv)
                    : createPublicKey(priv).export({format: "der", type: "spki"}).slice(-32));
            }
        "#])
        .arg(hex(&key))
        .arg(hex(message))
        .arg(signature.map_or_else(String::new, |s| hex(s)))
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn public(seed: u8) -> Key {
    ed25519([seed; 32], &[], None).try_into().unwrap()
}

fn sign(seed: u8, bytes: &[u8]) -> [u8; 64] {
    ed25519([seed; 32], bytes, None).try_into().unwrap()
}

struct Host;

impl SessionCrypto for Host {
    fn verify_ed25519(&self, key: &Key, bytes: &[u8], signature: &[u8; 64]) -> bool {
        ed25519(*key, bytes, Some(signature)) == [1]
    }

    fn decode(&self, payload: &str) -> Option<Evidence> {
        Some(Evidence {
            plan_hash: payload.into(),
            template_hash: "template".into(),
            action_node: "confirm".into(),
            instance: "instance".into(),
            owning_row: "row".into(),
            positions: positions(),
            disclosed_digest: "digest".into(),
            user_inputs: Values::new(),
            nonce: "nonce".into(),
            gesture_time: 2,
        })
    }

    fn disclosure_digest(&self, _: &Values) -> String {
        "digest".into()
    }
}

const fn source(plan: u8, bundle: u8) -> PlanSource {
    PlanSource {
        lineage: LineageId([8; 32]),
        plan_hash: PlanHash([plan; 32]),
        bundle_hash: [bundle; 32],
    }
}

const P0: PlanSource = source(0, 5);
const P1: PlanSource = source(1, 5);
const P2: PlanSource = source(2, 5);
const P3: PlanSource = source(3, 6);

fn link(from: PlanSource, to: PlanSource, seed: u8) -> SuccessionStatement {
    from.succession_to(&to, public(seed))
        .unwrap()
        .sign(|bytes| sign(seed, bytes))
        .unwrap()
}

fn endorsement(delegates: &[Key]) -> Endorsement<'_> {
    Endorsement {
        plan_hash: P0.plan_hash.0,
        issuer: public(1),
        succession_signers: delegates,
        revoked: false,
    }
}

#[test]
fn t_life_15_two_recompilations_and_a_source_change_replay_in_order() {
    let history = [P0, P1, P2, P3];
    let statements = [link(P0, P1, 1), link(P1, P2, 1), link(P2, P3, 1)];
    assert_eq!(
        statements.each_ref().map(|s| s.claim.bundle_hash),
        [Some(P0.bundle_hash), Some(P0.bundle_hash), None]
    );
    let frames = statements.each_ref().map(|s| s.encode().unwrap());
    let replay = frames.map(|bytes| SuccessionStatement::decode(&bytes).unwrap());
    assert_eq!(statements, replay);
    let chain = SuccessionChain {
        history: &history,
        statements: &replay,
    };
    assert_eq!(
        chain
            .verify(&Host, P0.plan_hash, P3.plan_hash)
            .unwrap()
            .iter()
            .map(VerifiedSigner::key)
            .collect::<Vec<_>>(),
        [public(1); 3]
    );
}

#[test]
fn t_life_15_rejects_self_succession_and_cycles_even_with_valid_signatures() {
    assert_eq!(P0.succession_to(&P0, public(1)), Err(RepeatedPlan));
    let mut self_link = P0.succession_to(&P1, public(1)).unwrap();
    self_link.successor_plan_hash = P0.plan_hash;
    for (history, statements) in [
        (
            vec![P0, P0],
            vec![self_link.sign(|bytes| sign(1, bytes)).unwrap()],
        ),
        (vec![P0, P1, P0], vec![link(P0, P1, 1), link(P1, P0, 1)]),
        (
            vec![P0, P1, P2, P1],
            vec![link(P0, P1, 1), link(P1, P2, 1), link(P2, P1, 1)],
        ),
    ] {
        let chain = SuccessionChain {
            history: &history,
            statements: &statements,
        };
        assert_eq!(
            chain.verify(&Host, P0.plan_hash, history.last().unwrap().plan_hash),
            Err(RepeatedPlan)
        );
    }
}

#[test]
fn t_life_15_rejects_duplicates_forks_gaps_and_extra_links() {
    let a = link(P0, P1, 1);
    let b = link(P1, P2, 1);
    let fork = link(P0, P2, 1);
    for statements in [
        vec![],
        vec![a.clone()],
        vec![fork.clone()],
        vec![a.clone(), a.clone()],
        vec![a.clone(), fork.clone()],
        vec![b.clone(), a.clone()],
        vec![a, b, fork],
    ] {
        let chain = SuccessionChain {
            history: &[P0, P1, P2],
            statements: &statements,
        };
        assert_eq!(
            chain.verify(&Host, P0.plan_hash, P2.plan_hash),
            Err(MissingLink)
        );
    }
}

#[test]
fn t_life_15_checks_signed_lineage_and_bundle_against_both_source_records() {
    let other = PlanSource {
        lineage: LineageId([9; 32]),
        ..P1
    };
    assert_eq!(P0.succession_to(&other, public(1)), Err(Lineage));
    let statement = link(P0, P1, 1);
    for (history, error) in [
        ([P0, other], Lineage),
        (
            [
                PlanSource {
                    lineage: other.lineage,
                    ..P0
                },
                other,
            ],
            Lineage,
        ),
        ([P0, source(1, 6)], Bundle),
        ([source(0, 6), P1], Bundle),
    ] {
        let chain = SuccessionChain {
            history: &history,
            statements: std::slice::from_ref(&statement),
        };
        assert_eq!(chain.verify(&Host, P0.plan_hash, P1.plan_hash), Err(error));
    }
}

#[test]
fn t_label_32_rejects_forgery_tampering_and_a_signature_in_the_gesture_domain() {
    let valid = link(P0, P1, 1);
    let mut forged = valid.clone();
    forged.signature = sign(2, &valid.claim.signing_bytes().unwrap());
    let mut tampered = valid.clone();
    tampered.signature[63] ^= 1;
    let mut stripped = valid.clone();
    stripped.claim.bundle_hash = None;
    let mut gesture = valid.clone();
    let bytes = valid.claim.signing_bytes().unwrap();
    gesture.signature = sign(
        1,
        &[
            b"cf-gesture\n".as_slice(),
            bytes.strip_prefix(b"cf-succession\n").unwrap(),
        ]
        .concat(),
    );
    for bad in [forged, tampered, stripped, gesture] {
        let chain = SuccessionChain {
            history: &[P0, P1],
            statements: &[bad],
        };
        assert_eq!(
            chain.verify(&Host, P0.plan_hash, P1.plan_hash),
            Err(Signature)
        );
    }
}

#[test]
fn t_label_32_only_one_live_endorsement_can_authorize_the_entire_chain() {
    let chain = SuccessionChain {
        history: &[P0, P1, P2],
        statements: &[link(P0, P1, 2), link(P1, P2, 3)],
    };
    let (a, b) = (public(2), public(3));
    let split = [
        endorsement(std::slice::from_ref(&a)),
        endorsement(std::slice::from_ref(&b)),
    ];
    let mut trust = PlanTrust {
        successor_trust: true,
        endorsements: &split,
        succession: Some(&chain),
    };
    assert!(!trust.endorses(&Host, P2.plan_hash.0));
    let delegates = [a, b];
    let together = [endorsement(&delegates)];
    trust.endorsements = &together;
    assert!(trust.endorses(&Host, P2.plan_hash.0));
    assert!(!trust.endorses(&Host, P3.plan_hash.0));
}

#[test]
fn t_label_32_rechecks_revocation_after_reloading_signed_evidence() {
    let original = [link(P0, P1, 1), link(P1, P2, 2)];
    let frames = original.each_ref().map(|s| s.encode().unwrap());
    let reloaded = frames
        .each_ref()
        .map(|f| SuccessionStatement::decode(f).unwrap());
    for revoked in [false, true] {
        for statements in [&original, &reloaded] {
            let delegates = [public(2)];
            let endorsements = [Endorsement {
                revoked,
                ..endorsement(&delegates)
            }];
            for count in 0..=2 {
                let history = &[P0, P1, P2][..=count];
                let chain = SuccessionChain {
                    history,
                    statements: &statements[..count],
                };
                let trust = PlanTrust {
                    successor_trust: true,
                    endorsements: &endorsements,
                    succession: Some(&chain),
                };
                let target = history[count].plan_hash.0;
                assert_eq!(trust.endorses(&Host, target), !revoked);
                let strict = PlanTrust {
                    successor_trust: false,
                    ..trust
                };
                assert_eq!(strict.endorses(&Host, target), count == 0 && !revoked);
            }
        }
    }
}

fn positions() -> Positions {
    [("space".into(), 1)].into()
}

struct Review<'a> {
    current: PlanSource,
    trust: PlanTrust<'a>,
    applied: bool,
}

impl Transaction for Review<'_> {
    fn review(&self, _: &str) -> Option<NonceRecord> {
        Some(NonceRecord {
            session: "session".into(),
            principal_key: public(4),
            claim_class: 0,
            nonce: "nonce".into(),
            issued_at: 1,
            expires_at: 3,
            instance: "instance".into(),
            owning_row: "row".into(),
            plan_hash: hex(&self.current.plan_hash.0),
            template_hash: "template".into(),
            action_node: "confirm".into(),
            positions: positions(),
            disclosed_bindings: Values::new(),
        })
    }

    fn current(&self, record: &NonceRecord) -> Option<ReviewState> {
        Some(ReviewState {
            plan_hash: record.plan_hash.clone(),
            template_hash: record.template_hash.clone(),
            action_node: record.action_node.clone(),
            positions: positions(),
            disclosed_bindings: Values::new(),
            inputs: Default::default(),
            arguments: Default::default(),
            endorsements: Default::default(),
            requires_presence: false,
            purpose: "confirm".into(),
            write_position: 2,
        })
    }

    fn plan_trust(&self, _: &NonceRecord) -> PlanTrust<'_> {
        PlanTrust { ..self.trust }
    }

    fn authorize(&self, _: &Action<'_>, _: &ReviewState) -> bool {
        true
    }

    fn consume_and_apply(&mut self, _: &Action<'_>) -> Result<(), Refusal> {
        self.applied = true;
        Ok(())
    }
}

fn review(trust: PlanTrust<'_>, current: PlanSource, reviewed: PlanSource) -> Result<(), Refusal> {
    let payload = hex(&reviewed.plan_hash.0);
    let signature = sign(
        4,
        &[b"cf-gesture\n".as_slice(), payload.as_bytes()].concat(),
    )
    .to_vec();
    let mut tx = Review {
        current,
        trust,
        applied: false,
    };
    let result = commit(
        &Host,
        &mut tx,
        Request {
            session: "session",
            key: &public(4),
            instance: "instance",
            owning_row: "row",
            action_node: "confirm",
            now: 2,
            gesture: Some(&SignedGesture { payload, signature }),
            presence: None,
        },
    );
    assert_eq!(tx.applied, result.is_ok());
    result
}

#[test]
fn t_label_32_review_requires_an_exact_endorsement_by_default() {
    let chain = SuccessionChain {
        history: &[P0, P1],
        statements: &[link(P0, P1, 1)],
    };
    let trust = PlanTrust {
        endorsements: &[endorsement(&[])],
        succession: Some(&chain),
        ..Default::default()
    };
    assert!(!trust.successor_trust);
    assert_eq!(review(trust, P1, P1), Err(Refusal::Endorsement));
    let direct = Endorsement {
        plan_hash: P1.plan_hash.0,
        ..endorsement(&[])
    };
    assert_eq!(
        review(
            PlanTrust {
                endorsements: &[direct],
                ..Default::default()
            },
            P1,
            P1
        ),
        Ok(())
    );
}

#[test]
fn t_label_32_review_accepts_issuer_or_named_delegate_but_never_an_old_gesture() {
    let delegates = [public(2)];
    for signer in [1, 2, 3] {
        let chain = SuccessionChain {
            history: &[P0, P1],
            statements: &[link(P0, P1, signer)],
        };
        let trust = PlanTrust {
            successor_trust: true,
            endorsements: &[endorsement(&delegates)],
            succession: Some(&chain),
        };
        assert_eq!(review(PlanTrust { ..trust }, P1, P0), Err(Refusal::Target));
        assert_eq!(
            review(trust, P1, P1),
            if signer == 3 {
                Err(Refusal::Endorsement)
            } else {
                Ok(())
            }
        );
    }
}

#[test]
fn t_label_32_review_requires_every_signature_across_two_hops() {
    let statements = [link(P0, P1, 1), link(P1, P2, 2)];
    let delegates = [public(2)];
    let endorsements = [endorsement(&delegates)];
    let check = |links: &[SuccessionStatement]| {
        let chain = SuccessionChain {
            history: &[P0, P1, P2],
            statements: links,
        };
        review(
            PlanTrust {
                successor_trust: true,
                endorsements: &endorsements,
                succession: Some(&chain),
            },
            P2,
            P2,
        )
    };
    assert_eq!(check(&statements), Ok(()));
    assert_eq!(check(&statements[1..]), Err(Refusal::Endorsement));
    for index in 0..2 {
        let mut bad = statements.clone();
        bad[index].signature[0] ^= 1;
        assert_eq!(check(&bad), Err(Refusal::Endorsement));
    }
}
