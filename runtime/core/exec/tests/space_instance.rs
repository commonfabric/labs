//! Contract tests for the host-side space instance and its durable journal.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{fs, path::PathBuf};

use commonfabric_core_exec::space_instance::{
    ChangeCause, Genesis, Me, Member, PrincipalId, Review, ReviewError, ReviewSurface,
    Role::*,
    Session, SignedReview, SpaceInstance, SpaceMessageKind,
    SpaceVerb::{self, *},
    SpaceVerbId,
    Subject::{Everyone, Principal},
    admits_message, not_found, role, space_review_signing_bytes,
};
use commonfabric_core_ir::{bundle::content_hash, plan::LineageId};
use commonfabric_core_kernel::trusted::{Evidence as TemplateEvidence, SessionCrypto, Values};
use commonfabric_core_store::{
    binding::Store,
    schema::outcome::{
        Disposition, Outcome, Reason,
        ReasonClass::{self, *},
    },
};

const A: PrincipalId = PrincipalId([1; 32]);
const B: PrincipalId = PrincipalId([2; 32]);
const C: PrincipalId = PrincipalId([3; 32]);
const ID: [u8; 32] = [9; 32];

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "space-instance-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> Store {
        Store::open(self.0.join("space")).unwrap()
    }

    fn create(&self, id: [u8; 32], sender: bool) -> SpaceInstance {
        SpaceInstance::create(
            self.store(),
            Genesis {
                space_id: id,
                first_owner: A,
                root_lineage: Some(LineageId([5; 32])),
                created_at_ms: 42,
            },
            sender,
        )
        .unwrap()
    }

    fn open(&self) -> SpaceInstance {
        SpaceInstance::open(self.store(), false).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

// The test verifier distinguishes every key and payload byte. Production
// signature verification belongs to the authenticated host.
struct Crypto;

fn signature(key: &[u8; 32], bytes: &[u8]) -> Vec<u8> {
    content_hash(&[key.as_slice(), bytes].concat()).to_vec()
}

impl SessionCrypto for Crypto {
    fn verify_principal(&self, key: &[u8; 32], _: &[u8], bytes: &[u8], sig: &[u8]) -> bool {
        signature(key, bytes) == sig
    }

    fn decode(&self, _: &str) -> Option<TemplateEvidence> {
        panic!("Unexpected template")
    }

    fn disclosure_digest(&self, _: &Values) -> String {
        panic!("Unexpected template")
    }
}

fn session(principal: PrincipalId) -> Session {
    Session {
        principal,
        session_signing_key: [principal.0[0] + 10; 32],
        acts_for: false,
    }
}

fn signed(review: Review, actor: PrincipalId) -> SignedReview {
    SignedReview {
        review,
        key: vec![],
        signature: signature(
            &session(actor).session_signing_key,
            &commonfabric_core_identity::cose::to_be_signed(&space_review_signing_bytes(&review)),
        ),
    }
}

fn review(
    space: &mut SpaceInstance,
    actor: PrincipalId,
    verb: SpaceVerbId,
    args_digest: [u8; 32],
) -> Review {
    let space_id = space.space_id();
    let issued = space
        .reviews()
        .issue_nonce(space_id, verb, actor, false, 100, 20)
        .unwrap();
    assert_eq!(issued.expires_at_ms, 120);
    Review {
        space_id,
        verb_id: verb,
        args_digest,
        nonce: issued.nonce,
        gesture_time_ms: 101,
        surface: ReviewSurface::Terminal,
    }
}

fn call(
    space: &mut SpaceInstance,
    actor: PrincipalId,
    event: u8,
    verb: SpaceVerb,
    evidence: Option<&SignedReview>,
) -> Outcome {
    space
        .invoke(&Crypto, session(actor), &[event; 16], verb, evidence, 110)
        .unwrap()
}

fn reviewed(space: &mut SpaceInstance, actor: PrincipalId, event: u8, verb: SpaceVerb) -> Outcome {
    let evidence = signed(review(space, actor, verb.id(), verb.args_digest()), actor);
    call(space, actor, event, verb, Some(&evidence))
}

fn committed(outcome: Outcome) {
    assert!(
        matches!(outcome.disposition, Disposition::Committed { .. }),
        "{outcome:?}"
    );
}

fn refused(outcome: Outcome, class: ReasonClass) {
    assert!(
        matches!(&outcome.disposition, Disposition::Refused {reason} if reason.class() == class),
        "{outcome:?}"
    );
}

#[test]
fn t_space_3_checks_each_message_class_against_the_role() {
    use SpaceMessageKind::*;
    for (kind, minimum) in [
        (Open, Sender),
        (DescribeVerbs, Sender),
        (SendEvent, Sender),
        (ReadOwnOutcome, Sender),
        (ReadNamedRow, Sender),
        (Me, Sender),
        (Subscribe, Reader),
        (Read, Reader),
        (Write, Writer),
        (CreateInstance, Writer),
        (Administer, Owner),
    ] {
        assert!(!admits_message(None, kind));
        for r in [Sender, Reader, Writer, Owner] {
            assert_eq!(admits_message(Some(r), kind), r >= minimum);
        }
    }
}

#[test]
fn t_space_3_leave_keeps_everyone_and_views_observe_authority() {
    let dir = Fixture::new();
    let mut s = dir.create(ID, true);
    let meta = s.space(A).unwrap();
    assert_eq!(
        (meta.space_id, meta.root_lineage, meta.created_at_ms),
        (ID, Some(LineageId([5; 32])), 42)
    );
    assert!(!meta.deleted && !meta.is_home);
    assert_eq!(
        s.me(A),
        Ok(Me {
            role: Owner,
            entry_id: s.store().members().me(A).unwrap().personal.map(|e| e.id),
            from_own_entry: true
        })
    );
    committed(reviewed(&mut s, A, 1, Grant(Principal(B), Sender)));
    assert_eq!(s.me(B).unwrap().role, Sender);
    let birth = s.me(B).unwrap().entry_id.unwrap();
    assert_eq!(s.space(B), Err(Reason::not_found()));
    assert_eq!(s.members(B), Err(Reason::not_found()));
    assert_eq!(s.changes(B), Err(Reason::not_found()));
    drop(s);
    let mut s = dir.open();
    assert_eq!(s.me(B).unwrap().role, Sender);
    committed(reviewed(&mut s, A, 3, Grant(Principal(B), Reader)));
    assert_eq!(s.space(B), Ok(meta));
    committed(reviewed(&mut s, A, 4, Grant(Everyone, Writer)));
    assert_eq!(
        s.me(B),
        Ok(Me {
            role: Writer,
            entry_id: Some(birth),
            from_own_entry: false
        })
    );
    assert_eq!(s.me(C).unwrap().role, Writer);
    assert_eq!(s.me(C).unwrap().entry_id, None);
    refused(reviewed(&mut s, A, 5, Grant(Everyone, Owner)), Guard);
    let owner = ReasonClass::Role(Owner);
    refused(call(&mut s, B, 6, Revoke(Everyone), None), owner);
    let left = call(&mut s, B, 7, Leave, None);
    committed(left.clone());
    assert_eq!(call(&mut s, B, 7, Leave, None), left);
    assert_eq!(s.role(B), Some(Writer));
    refused(call(&mut s, B, 8, Leave, None), Guard);
    assert_eq!(
        s.members(A).unwrap(),
        vec![
            Member {
                subject: Principal(A),
                role: Owner,
                changed_at: 1
            },
            Member {
                subject: Everyone,
                role: Writer,
                changed_at: 4
            },
        ]
    );
    let changes = s.changes(A).unwrap();
    assert_eq!(changes.len(), 5);
    assert_eq!(changes[0].cause, ChangeCause::Genesis);
    let last = changes[4];
    assert_eq!(
        (last.at, last.cause, last.by, last.subject),
        (5, ChangeCause::Leave, Some(B), Principal(B))
    );
    assert_eq!(
        (last.before, last.after, last.surface, last.evidence_digest),
        (Some(Reader), None, None, None)
    );
}

#[test]
fn t_space_4_only_the_relation_admits_a_principal() {
    let dir = Fixture::new();
    let store = dir.store();
    let live = store.members().clone();
    assert_eq!(role(&live, A), None);
    drop(store);
    let mut s = dir.create(ID, false);
    for actor in [B, C, PrincipalId(ID)] {
        assert_eq!(s.me(actor), Err(Reason::not_found()));
        assert_eq!(s.space(actor), Err(Reason::not_found()));
        assert_eq!(s.members(actor), Err(Reason::not_found()));
        assert_eq!(s.changes(actor), Err(Reason::not_found()));
        assert_eq!(call(&mut s, actor, 1, Leave, None), not_found(&[1; 16]));
    }
}

#[test]
fn t_space_5_serializes_both_orders_of_two_owner_leaves() {
    for (first, second) in [(A, B), (B, A)] {
        let dir = Fixture::new();
        let mut s = dir.create(ID, false);
        committed(reviewed(&mut s, A, 1, Grant(Principal(B), Owner)));
        committed(reviewed(&mut s, B, 1, Grant(Principal(C), Reader)));
        assert_eq!(s.members(A), s.members(B));
        committed(call(&mut s, first, 2, Leave, None));
        refused(call(&mut s, second, 2, Leave, None), Guard);
        refused(
            reviewed(&mut s, second, 3, Revoke(Principal(second))),
            Guard,
        );
        refused(
            reviewed(&mut s, second, 4, Grant(Principal(second), Writer)),
            Guard,
        );
        assert_eq!(s.role(first), None);
        assert_eq!(s.role(second), Some(Owner));
        assert_eq!(s.changes(second).unwrap().len(), 4);
    }
}

#[test]
fn t_space_5_home_fixes_the_named_owner_and_allows_only_senders() {
    let dir = Fixture::new();
    let mut s = dir.create(A.0, true);
    assert!(s.space(A).unwrap().is_home);
    for (i, r) in [Owner, Reader, Writer].into_iter().enumerate() {
        refused(reviewed(&mut s, A, i as u8, Grant(Principal(B), r)), Guard);
        refused(reviewed(&mut s, A, 10 + i as u8, Grant(Everyone, r)), Guard);
    }
    refused(reviewed(&mut s, A, 20, Grant(Principal(A), Sender)), Guard);
    refused(reviewed(&mut s, A, 21, Revoke(Principal(A))), Guard);
    refused(call(&mut s, A, 22, Leave, None), Guard);
    committed(reviewed(&mut s, A, 23, Grant(Principal(B), Sender)));
    assert_eq!(s.role(B), Some(Sender));
    assert_eq!(s.changes(A).unwrap().len(), 2);
}

#[test]
fn t_space_6_rechecks_direct_and_everyone_access_on_the_same_session() {
    for subject in [Principal(B), Everyone] {
        let dir = Fixture::new();
        let mut s = dir.create(ID, false);
        committed(reviewed(&mut s, A, 1, Grant(Principal(C), Reader)));
        committed(reviewed(&mut s, A, 2, Grant(subject, Reader)));
        assert!(s.space(B).is_ok());
        let queued = session(B);
        committed(reviewed(&mut s, A, 3, Revoke(subject)));
        assert_eq!(s.space(B), Err(Reason::not_found()));
        assert_eq!(
            s.invoke(&Crypto, queued, &[1; 16], Leave, None, 110)
                .unwrap(),
            not_found(&[1; 16])
        );
        assert!(s.space(A).is_ok() && s.space(C).is_ok());
        committed(reviewed(&mut s, A, 4, Grant(subject, Reader)));
        assert!(s.space(B).is_ok());
    }
}

#[test]
fn t_space_7_binds_review_to_the_arguments_and_retries_to_the_actor_and_target() {
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    let grant = Grant(Principal(B), Reader);
    for verb in [grant, Revoke(Principal(A))] {
        refused(call(&mut s, A, 1, verb, None), Evidence);
    }
    let evidence = signed(review(&mut s, A, grant.id(), grant.args_digest()), A);
    refused(
        call(&mut s, A, 2, Grant(Principal(C), Reader), Some(&evidence)),
        Evidence,
    );
    refused(
        call(&mut s, A, 3, Grant(Principal(B), Writer), Some(&evidence)),
        Evidence,
    );
    let delegated = Session {
        acts_for: true,
        ..session(A)
    };
    refused(
        s.invoke(&Crypto, delegated, &[4; 16], grant, Some(&evidence), 110)
            .unwrap(),
        Evidence,
    );
    assert_eq!(s.changes(A).unwrap().len(), 1);
    let original = call(&mut s, A, 5, grant, Some(&evidence));
    committed(original.clone());
    assert_eq!(call(&mut s, A, 5, grant, Some(&evidence)), original);
    refused(call(&mut s, A, 6, grant, Some(&evidence)), Evidence);
    drop(s);
    let mut s = dir.open();
    assert_eq!(call(&mut s, A, 5, grant, Some(&evidence)), original);
    refused(call(&mut s, A, 7, grant, Some(&evidence)), Evidence);
    refused(call(&mut s, A, 1, grant, Some(&evidence)), Evidence);
    let changes = s.changes(A).unwrap();
    assert_eq!(changes.len(), 2);
    let record = changes[1];
    assert_eq!(
        (record.at, record.by, record.subject, record.cause),
        (2, Some(A), Principal(B), ChangeCause::Grant)
    );
    assert_eq!(
        (record.before, record.after, record.surface),
        (None, Some(Reader), Some(ReviewSurface::Terminal))
    );
    let mut bytes = space_review_signing_bytes(&evidence.review);
    bytes.extend(&evidence.signature);
    assert_eq!(record.evidence_digest, Some(content_hash(&bytes)));
    committed(reviewed(&mut s, A, 8, grant));
    assert_eq!(s.changes(A).unwrap().len(), 2);
    refused(call(&mut s, A, 9, Delete(ID), None), Evidence);
    assert!(s.space(A).is_ok());
    committed(reviewed(&mut s, A, 10, Revoke(Principal(B))));
    refused(call(&mut s, A, 11, grant, Some(&evidence)), Evidence);
    assert_eq!(s.role(B), None);
    refused(call(&mut s, A, 12, Delete(ID), None), Evidence);
    refused(
        call(
            &mut s,
            A,
            13,
            DeleteWithGuard {
                space: ID,
                only_if_unshared: true,
            },
            None,
        ),
        Evidence,
    );
    assert_eq!(call(&mut s, A, 5, grant, Some(&evidence)), original);
    assert_eq!(s.role(B), None);
}

#[test]
fn t_space_8_restore_keeps_the_live_relation_history_and_consumed_nonce() {
    let dir = Fixture::new();
    let path = dir.0.join("space");
    let backup = dir.0.join("backup");
    dir.create(ID, false).into_store().unwrap().park().unwrap();
    fs::copy(&path, &backup).unwrap();
    let mut s = dir.open();
    committed(reviewed(&mut s, A, 1, Grant(Principal(B), Writer)));
    committed(reviewed(&mut s, A, 2, Grant(Principal(C), Reader)));
    let revoke = Revoke(Principal(B));
    let evidence = signed(
        Review {
            surface: ReviewSurface::Shell,
            ..review(&mut s, A, revoke.id(), revoke.args_digest())
        },
        A,
    );
    let receipt = call(&mut s, A, 3, revoke, Some(&evidence));
    committed(receipt.clone());
    let history = s.changes(A).unwrap().to_vec();
    let members = s.members(A).unwrap();
    let change = history[3];
    assert_eq!(
        (change.cause, change.before, change.after, change.surface),
        (
            ChangeCause::Revoke,
            Some(Writer),
            None,
            Some(ReviewSurface::Shell)
        )
    );
    let store = s.into_store().unwrap();
    let records = store.authority_records().unwrap();
    let s = SpaceInstance::open(store, false).unwrap();
    assert_eq!(s.members(A).unwrap(), members);
    assert_eq!(s.changes(A).unwrap(), history);
    s.into_store().unwrap().park().unwrap();
    fs::copy(backup, path).unwrap();
    let mut store = dir.store();
    store.restore_authority(&records).unwrap();
    let mut s = SpaceInstance::open(store, false).unwrap();
    assert_eq!(s.members(A).unwrap(), members);
    assert_eq!(s.changes(A).unwrap(), history);
    assert_eq!(s.role(B), None);
    assert_eq!(s.role(C), Some(Reader));
    refused(call(&mut s, A, 3, revoke, Some(&evidence)), Evidence);
    refused(call(&mut s, A, 4, revoke, Some(&evidence)), Evidence);
}

#[test]
fn t_space_9_only_a_sole_owner_can_confirm_deletion_and_every_message_then_misses() {
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    committed(reviewed(&mut s, A, 1, Grant(Principal(B), Owner)));
    refused(reviewed(&mut s, A, 2, Delete(ID)), Guard);
    let delete = Delete(ID);
    let pending = signed(review(&mut s, A, delete.id(), delete.args_digest()), A);
    committed(reviewed(&mut s, B, 3, Grant(Principal(A), Reader)));
    refused(reviewed(&mut s, B, 4, Delete([8; 32])), Guard);
    assert!(matches!(
        s.reviews().issue_nonce(ID, delete.id(), A, false, 100, 20),
        Err(ReviewError::Refused(reason)) if reason.class() == NotFound
    ));
    let owner = ReasonClass::Role(Owner);
    refused(call(&mut s, A, 5, delete, Some(&pending)), owner);
    committed(reviewed(&mut s, B, 6, Delete(ID)));
    let check = |s: &mut SpaceInstance| {
        assert!(s.deleted());
        for actor in [A, B, C] {
            assert_eq!(s.me(actor), Err(Reason::not_found()));
            assert_eq!(s.space(actor), Err(Reason::not_found()));
            assert_eq!(s.members(actor), Err(Reason::not_found()));
            assert_eq!(s.changes(actor), Err(Reason::not_found()));
            for verb in [Grant(Everyone, Reader), Revoke(Everyone), Leave, Delete(ID)] {
                assert_eq!(call(s, actor, 6, verb, None), not_found(&[6; 16]));
                assert!(
                    matches!(s.reviews().issue_nonce(ID, verb.id(), actor, false, 100, 1),
                    Err(ReviewError::Refused(reason)) if reason.class() == NotFound)
                );
            }
        }
    };
    check(&mut s);
    drop(s);
    check(&mut dir.open());
}

#[test]
fn t_space_12_rejects_each_invalid_review_before_and_after_reopening() {
    for surface in [ReviewSurface::Terminal, ReviewSurface::Native] {
        reject_invalid_reviews(surface);
    }
}

fn reject_invalid_reviews(surface_kind: ReviewSurface) {
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    committed(reviewed(&mut s, A, 1, Grant(Principal(B), Owner)));
    let mut cases = vec![];
    let mut outstanding = vec![];
    let digest = content_hash(b"arguments");
    for verb in [
        SpaceVerbId::Grant,
        SpaceVerbId::Revoke,
        SpaceVerbId::Delete,
        SpaceVerbId::Invite,
    ] {
        assert!(
            matches!(s.reviews().issue_nonce(ID, verb, A, true, 100, 20),
            Err(ReviewError::Refused(reason)) if reason.class() == Evidence)
        );
        let valid = Review {
            surface: surface_kind,
            ..review(&mut s, A, verb, digest)
        };
        let other = if verb == SpaceVerbId::Grant {
            SpaceVerbId::Revoke
        } else {
            SpaceVerbId::Grant
        };
        let foreign = review(&mut s, B, verb, digest);
        let wrong_verb = review(&mut s, A, other, digest);
        let evidence = signed(valid, A);
        let mut surface = evidence.clone();
        surface.review.surface = ReviewSurface::Shell;
        let mut time = evidence.clone();
        time.review.gesture_time_ms += 1;
        let invalid = [
            signed(
                Review {
                    args_digest: [4; 32],
                    ..valid
                },
                A,
            ),
            signed(
                Review {
                    verb_id: other,
                    ..valid
                },
                A,
            ),
            signed(
                Review {
                    space_id: A.0,
                    ..valid
                },
                A,
            ),
            signed(
                Review {
                    nonce: foreign.nonce,
                    ..valid
                },
                A,
            ),
            signed(
                Review {
                    nonce: wrong_verb.nonce,
                    ..valid
                },
                A,
            ),
            signed(
                Review {
                    nonce: [0; 32],
                    ..valid
                },
                A,
            ),
            signed(valid, B),
            surface,
            time,
        ];
        cases.push((verb, evidence, invalid));
        // The claim lives from 100 to 120 on the server's clock. A device's
        // clock can be behind it or ahead.
        for gesture_time_ms in [40, 110, 180] {
            let valid = Review {
                surface: surface_kind,
                gesture_time_ms,
                ..review(&mut s, A, verb, digest)
            };
            outstanding.push((verb, signed(valid, A)));
        }
    }
    let check = |s: &mut SpaceInstance| {
        for (verb, evidence, invalid) in &cases {
            let mut reject = |actor, proof, now| {
                let result = s
                    .reviews()
                    .verify_and_consume_evidence(&Crypto, actor, *verb, digest, proof, now);
                assert!(
                    matches!(&result, Err(ReviewError::Refused(reason)) if reason.class() == Evidence),
                    "{verb:?} {result:?}"
                );
            };
            reject(session(A), None, 110);
            reject(
                Session {
                    acts_for: true,
                    ..session(A)
                },
                Some(evidence),
                110,
            );
            for tampered in invalid {
                reject(session(A), Some(tampered), 110);
            }
            reject(session(A), Some(evidence), 121);
        }
    };
    check(&mut s);
    drop(s);
    let mut s = dir.open();
    check(&mut s);
    for (verb, fresh) in &outstanding {
        s.reviews()
            .verify_and_consume_evidence(&Crypto, session(A), *verb, digest, Some(fresh), 120)
            .unwrap();
    }
    let reject_replay = |s: &mut SpaceInstance| {
        for (verb, fresh) in &outstanding {
            assert!(
                matches!(s.reviews().verify_and_consume_evidence(&Crypto, session(A), *verb, digest, Some(fresh), 120),
                Err(ReviewError::Refused(reason)) if reason.class() == Evidence)
            );
        }
    };
    reject_replay(&mut s);
    drop(s);
    reject_replay(&mut dir.open());
}

#[test]
fn t_space_12_native_changes_retain_the_signed_surface_in_the_space_log() {
    use commonfabric_core_exec::space_instance::{InvitationSettings, Invite};
    use commonfabric_core_store::log::read_batch;

    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    s.set_invitation_settings(InvitationSettings {
        invitation_by_secret: false,
        max_lifetime_ms: 100,
    });
    let mut expected = Vec::new();
    for (n, verb) in [
        Grant(Principal(B), Reader),
        Revoke(Principal(B)),
        SpaceVerb::Invite(Invite {
            id: [8; 16],
            role: Reader,
            addressee: Some(B),
            max_uses: 1,
            expires_at_ms: 150,
            note: "Join",
            space_name: None,
            inviter_name: None,
            secret: None,
        }),
        Delete(ID),
    ]
    .into_iter()
    .enumerate()
    {
        let proof = signed(
            Review {
                surface: ReviewSurface::Native,
                ..review(&mut s, A, verb.id(), verb.args_digest())
            },
            A,
        );
        committed(call(&mut s, A, n as u8 + 1, verb, Some(&proof)));
        let mut bytes = space_review_signing_bytes(&proof.review);
        bytes.extend(proof.signature);
        let mut record = vec![ReviewSurface::Native as u8];
        record.extend(content_hash(&bytes));
        expected.push(record);
    }
    // Deletion closes every view. Inspect the committed inputs before the
    // directory removes the space file.
    let check = |s: &SpaceInstance| {
        assert!(s.deleted());
        let logged = s
            .store()
            .read(|snapshot| {
                let head = snapshot.image_positions()?;
                let mut records = vec![];
                for batch in 1..=head.batch {
                    let record = read_batch(snapshot, head.generation, batch)?.unwrap();
                    records.extend(record.events.into_iter().filter_map(|e| e.evidence));
                }
                Ok(records)
            })
            .unwrap();
        assert_eq!(logged, expected);
    };
    check(&s);
    drop(s);
    check(&dir.open());
}

#[test]
fn restart_keeps_the_receipt_and_member_in_one_file() {
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    let grant = Grant(Principal(B), Writer);
    let proof = signed(review(&mut s, A, grant.id(), grant.args_digest()), A);
    let result = call(&mut s, A, 1, grant, Some(&proof));
    committed(result.clone());
    s.into_store().unwrap().park().unwrap();

    assert!(!dir.0.join("space.members").exists());
    assert!(!dir.0.join("space.space").exists());
    let mut s = dir.open();
    assert_eq!(s.role(B), Some(Writer));
    assert_eq!(call(&mut s, A, 1, grant, Some(&proof)), result);
    refused(call(&mut s, A, 2, grant, Some(&proof)), Evidence);
    drop(s);
    assert_eq!(dir.open().changes(A).unwrap().len(), 2);
}

#[test]
fn t_space_12_pins_the_grant_argument_and_signing_domains() {
    fn hex(bytes: [u8; 32]) -> String {
        bytes.map(|byte| format!("{byte:02x}")).concat()
    }

    let verb = Grant(Principal(B), Reader);
    assert_eq!(
        hex(verb.args_digest()),
        "8cf84dc0adf1168624ae447a125eacf06f53aac4cab20c2c714736970c16b29f"
    );
    let payload = space_review_signing_bytes(&Review {
        space_id: ID,
        verb_id: verb.id(),
        args_digest: verb.args_digest(),
        nonce: [8; 32],
        gesture_time_ms: 101,
        surface: ReviewSurface::Terminal,
    });
    assert_eq!(
        hex(content_hash(&payload)),
        "3c08ac2dba076150a31f008e7679d44752933d93750365e7f3f8f14500217e28"
    );
}

#[test]
fn genesis_requires_an_empty_relation_and_stored_genesis_on_reopen() {
    let dir = Fixture::new();
    let mut store = dir.store();
    store.set_member(Principal(A), Some(Owner)).unwrap();
    store.set_member(Principal(B), Some(Owner)).unwrap();
    let genesis = Genesis {
        space_id: ID,
        first_owner: A,
        root_lineage: None,
        created_at_ms: 10,
    };
    assert!(SpaceInstance::create(store, genesis, false).is_err());
    assert!(SpaceInstance::open(dir.store(), false).is_err());

    let other = Store::open(dir.0.join("other")).unwrap();

    let s = SpaceInstance::create(other, genesis, false).unwrap();
    assert_eq!(s.space(A).unwrap().root_lineage, None);
    drop(s);
    let store = dir.store();

    assert!(SpaceInstance::open(store, false).is_err());
}

#[test]
fn t_space_7_a_refused_guard_preserves_the_review_for_a_distinct_event() {
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    let revoke = Revoke(Principal(A));
    let proof = signed(review(&mut s, A, revoke.id(), revoke.args_digest()), A);
    refused(call(&mut s, A, 1, revoke, Some(&proof)), Guard);
    committed(reviewed(&mut s, A, 2, Grant(Principal(B), Owner)));
    drop(s);
    let mut s = dir.open();
    refused(call(&mut s, A, 1, revoke, Some(&proof)), Guard);
    committed(call(&mut s, A, 3, revoke, Some(&proof)));
    assert_eq!(s.role(A), None);
    assert_eq!(s.members(B).unwrap().len(), 1);
}

#[test]
fn a_forwarded_grant_cannot_be_used_again_after_revocation() {
    use commonfabric_core_exec::space_instance::ActEvidence;
    use commonfabric_core_kernel::trusted::interaction::{Act, SignedAct};
    let dir = Fixture::new();
    let mut s = dir.create(ID, false);
    let grant = Grant(Principal(B), Reader);
    let forward = |s: &mut SpaceInstance, event: u8, space, verb| {
        let proof = ActEvidence::Interaction {
            signed: SignedAct {
                act: Act {
                    space,
                    verb: grant.id() as u32,
                    terms: grant.arguments(),
                },
                surface: ReviewSurface::Shell as u8,
                until_ms: 200,
            },
            nonce: [75; 32],
            digest: [76; 32],
        };
        s.invoke_in(
            &Crypto,
            session(A),
            &[event; 16],
            verb,
            Some(proof),
            110,
            None,
        )
        .unwrap()
    };
    refused(forward(&mut s, 1, [8; 32], grant), Evidence);
    refused(
        forward(&mut s, 2, ID, Grant(Principal(C), Reader)),
        Evidence,
    );
    refused(
        forward(&mut s, 3, ID, Grant(Principal(B), Writer)),
        Evidence,
    );
    committed(forward(&mut s, 4, ID, grant));
    committed(reviewed(&mut s, A, 5, Revoke(Principal(B))));
    drop(s);
    let mut s = dir.open();
    // A retry returns the existing receipt. A fresh event cannot spend it again.
    committed(forward(&mut s, 4, ID, grant));
    refused(forward(&mut s, 6, ID, grant), Evidence);
    assert_eq!(s.role(B), None);
}
