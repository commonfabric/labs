//! Host executor contracts for invitations, membership replay and sender policy.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{fs, path::PathBuf};

use commonfabric_core_exec::space_instance::{
    Busy, ChangeCause, Genesis, InvitationPreview, InvitationSettings, InvitationState, Invite,
    PrincipalId, QueueLimits, Redeemed, Review, ReviewError, ReviewEvidence, ReviewSurface,
    Role::*,
    RowViewer, SPACE_VERBS, SPACE_VIEWS, SenderQueueQuota, Session, SpaceInstance,
    SpaceMessageKind,
    SpaceVerb::{self, Grant, Redeem, Revoke, Withdraw},
    SpaceVerbId,
    Subject::{Everyone, Principal},
    admit_sender_verb, admits_message, may_read_outcome, not_found, sender_may_read_row,
    space_review_signing_bytes,
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{LineageId, PlanHash},
};
use commonfabric_core_kernel::{
    Atom, Clearance, FactoredLabel, Label, MemoPosition, make_principal,
    trusted::{Evidence, SessionCrypto, Values},
};
use commonfabric_core_store::{
    binding::Store,
    history::{Input, recover},
    instances::Instance,
    log::EventOutcome,
    schema::{
        Value,
        outcome::{
            Disposition, Outcome,
            ReasonClass::{self, *},
            Shown,
        },
    },
};

const A: PrincipalId = PrincipalId([1; 32]);
const B: PrincipalId = PrincipalId([2; 32]);
const C: PrincipalId = PrincipalId([3; 32]);
const D: PrincipalId = PrincipalId([4; 32]);
const SPACE: [u8; 32] = [9; 32];
const SECRET: &[u8] = b"client-only invitation secret";
const SETTINGS: InvitationSettings = InvitationSettings {
    invitation_by_secret: true,
    max_lifetime_ms: 100,
};
const OPEN: Invite<'static> = Invite {
    id: [11; 16],
    role: Reader,
    addressee: None,
    max_uses: 2,
    expires_at_ms: 100,
    note: "Welcome",
    space_name: Some("Café"),
    inviter_name: Some("Renée"),
    secret: Some(SECRET),
};
const NAMED: Invite<'static> = Invite {
    id: [12; 16],
    role: Writer,
    addressee: Some(B),
    max_uses: 1,
    secret: None,
    ..OPEN
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sharing-{}-{}",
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
        let mut s = SpaceInstance::create(
            self.store(),
            Genesis {
                space_id: id,
                first_owner: A,
                root_lineage: Some(LineageId([5; 32])),
                created_at_ms: 1,
            },
            sender,
        )
        .unwrap();
        s.set_invitation_settings(SETTINGS);
        s
    }

    fn open(&self) -> SpaceInstance {
        let mut s = SpaceInstance::open(self.store(), true).unwrap();
        s.set_invitation_settings(SETTINGS);
        s
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn restore(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join(name), bytes).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn park(s: SpaceInstance) {
    s.into_store().unwrap().park().unwrap();
}

struct Crypto;

impl SessionCrypto for Crypto {
    fn verify_principal(&self, key: &[u8; 32], _: &[u8], bytes: &[u8], signature: &[u8]) -> bool {
        signature == content_hash(&[key.as_slice(), bytes].concat())
    }

    fn decode(&self, _: &str) -> Option<Evidence> {
        panic!("Unexpected template")
    }

    fn disclosure_digest(&self, _: &Values) -> String {
        panic!("Unexpected template")
    }
}

fn session(principal: PrincipalId) -> Session {
    Session {
        principal,
        session_signing_key: principal.0,
        acts_for: false,
    }
}

fn review(s: &mut SpaceInstance, actor: PrincipalId, verb: SpaceVerb<'_>) -> ReviewEvidence {
    let space_id = s.space_id();
    let nonce = s
        .reviews()
        .issue_nonce(space_id, verb.id(), actor, false, 1, 40)
        .unwrap()
        .nonce;
    let review = Review {
        space_id,
        verb_id: verb.id(),
        args_digest: verb.args_digest(),
        nonce,
        gesture_time_ms: 2,
        surface: ReviewSurface::Terminal,
    };
    ReviewEvidence {
        review,
        key: vec![],
        signature: content_hash(
            &[
                actor.0.to_vec(),
                commonfabric_core_identity::cose::to_be_signed(&space_review_signing_bytes(
                    &review,
                )),
            ]
            .concat(),
        )
        .to_vec(),
    }
}

fn reviewed(s: &mut SpaceInstance, actor: PrincipalId, event: u8, verb: SpaceVerb<'_>) -> Outcome {
    let evidence = review(s, actor, verb);
    s.invoke(
        &Crypto,
        session(actor),
        &[event; 16],
        verb,
        Some(&evidence),
        10,
    )
    .unwrap()
}

fn committed(outcome: &Outcome) -> u64 {
    let Disposition::Committed { positions, .. } = &outcome.disposition else {
        panic!("Expected a commit, got {outcome:?}")
    };
    positions.space
}

fn refused(outcome: Outcome, class: ReasonClass) {
    assert!(
        matches!(outcome.disposition, Disposition::Refused { ref reason } if reason.class() == class),
        "{outcome:?}"
    );
}

fn issue(s: &mut SpaceInstance, args: Invite<'_>) {
    committed(&reviewed(s, A, args.id[0], SpaceVerb::Invite(args)));
}

fn encode(receipt: Outcome) -> Vec<u8> {
    let applied = matches!(receipt.disposition, Disposition::Committed { .. });
    EventOutcome::Invocation {
        receipt: Box::new(receipt),
        applied,
    }
    .encode()
    .unwrap()
}

#[test]
fn t_share_1_owner_views_and_reviewed_terms() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    for name in ["invitations", "invitation", "redemptions"] {
        assert!(SPACE_VIEWS.contains(&name));
    }
    for name in ["invite", "withdraw", "redeem"] {
        assert!(SPACE_VERBS.iter().any(|(verb, _)| *verb == name));
    }
    s.set_invitation_settings(InvitationSettings {
        invitation_by_secret: false,
        ..SETTINGS
    });
    refused(reviewed(&mut s, A, 1, SpaceVerb::Invite(OPEN)), Guard);
    issue(&mut s, NAMED);
    s.set_invitation_settings(SETTINGS);
    for (i, args) in [
        Invite {
            role: Owner,
            ..OPEN
        },
        Invite {
            role: Sender,
            ..OPEN
        },
        Invite {
            expires_at_ms: 111,
            ..OPEN
        },
        Invite {
            expires_at_ms: 10,
            ..OPEN
        },
        Invite {
            max_uses: 0,
            ..OPEN
        },
        Invite {
            max_uses: 2,
            id: OPEN.id,
            ..NAMED
        },
        Invite {
            secret: Some(&[5; 15]),
            ..OPEN
        },
        Invite {
            space_name: Some(&"🌻".repeat(201)),
            ..OPEN
        },
        Invite {
            inviter_name: Some(&"é".repeat(201)),
            ..OPEN
        },
        Invite {
            space_name: Some(std::str::from_utf8(SECRET).unwrap()),
            ..OPEN
        },
        Invite {
            inviter_name: Some(std::str::from_utf8(SECRET).unwrap()),
            ..OPEN
        },
        Invite {
            note: &"é".repeat(501),
            ..OPEN
        },
    ]
    .into_iter()
    .enumerate()
    {
        refused(
            reviewed(&mut s, A, 20 + i as u8, SpaceVerb::Invite(args)),
            Guard,
        );
    }
    let verb = SpaceVerb::Invite(OPEN);
    refused(
        s.invoke(&Crypto, session(A), &[3; 16], verb, None, 10)
            .unwrap(),
        Evidence,
    );
    let proof = review(&mut s, A, verb);
    refused(
        s.invoke(&Crypto, session(A), &[3; 16], verb, Some(&proof), 10)
            .unwrap(),
        Evidence,
    );
    for (i, args) in [
        Invite {
            role: Writer,
            ..OPEN
        },
        Invite {
            addressee: Some(C),
            ..OPEN
        },
        Invite {
            id: [9; 16],
            ..OPEN
        },
        Invite {
            expires_at_ms: 80,
            ..OPEN
        },
        Invite {
            max_uses: 1,
            ..OPEN
        },
        Invite {
            space_name: None,
            ..OPEN
        },
        Invite {
            inviter_name: Some("Other"),
            ..OPEN
        },
        Invite {
            note: "Other",
            ..OPEN
        },
        Invite {
            secret: Some(&[4; 32]),
            ..OPEN
        },
    ]
    .into_iter()
    .enumerate()
    {
        refused(
            s.invoke(
                &Crypto,
                session(A),
                &[40 + i as u8; 16],
                SpaceVerb::Invite(args),
                Some(&proof),
                10,
            )
            .unwrap(),
            Evidence,
        );
    }
    let original = s
        .invoke(&Crypto, session(A), &[4; 16], verb, Some(&proof), 10)
        .unwrap();
    assert_eq!(committed(&original), 2);
    committed(&reviewed(&mut s, A, 5, Grant(Principal(C), Writer)));
    assert!(matches!(
        s.reviews().issue_nonce(SPACE, verb.id(), C, false, 1, 40),
        Err(ReviewError::Refused(reason)) if reason.class() == NotFound
    ));
    refused(
        s.invoke(&Crypto, session(C), &[6; 16], verb, Some(&proof), 10)
            .unwrap(),
        NotFound,
    );
    park(s);
    let mut s = dir.open();
    assert_eq!(
        s.invoke(&Crypto, session(A), &[4; 16], verb, None, 200)
            .unwrap(),
        original
    );
    refused(
        s.invoke(&Crypto, session(A), &[7; 16], verb, Some(&proof), 10)
            .unwrap(),
        Evidence,
    );
    let views = s.invitations(A, 10).unwrap();
    assert_eq!(views.len(), 2);
    assert_eq!((views[0].addressee, views[0].remaining_uses), (Some(B), 1));
    assert_eq!(
        (views[1].state, views[1].remaining_uses),
        (InvitationState::Active, 2)
    );
    assert!(!format!("{views:?}").contains("digest"));
    for actor in [B, C, D] {
        assert_eq!(s.invitations(actor, 10), Err(NotFound));
        assert_eq!(s.redemptions(actor), Err(NotFound));
        assert!(s.withdraw(session(actor), &[8; 16], OPEN.id).is_err());
    }
    assert!(s.redemptions(A).unwrap().is_empty());
}

fn assert_joined(s: &SpaceInstance) {
    let changes = s.changes(A).unwrap();
    assert_eq!(changes.len(), 2);
    let change = changes[1];
    assert_eq!(
        (
            change.at,
            change.by,
            change.subject,
            change.before,
            change.after,
            change.cause
        ),
        (
            3,
            Some(B),
            Principal(B),
            None,
            Some(Writer),
            ChangeCause::Redemption(NAMED.id)
        )
    );
    assert_eq!(s.members(A).unwrap()[1].changed_at, change.at);
    let records = s.redemptions(A).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].position, records[0].principal), (change.at, B));
    let invitation = &s.invitations(A, 20).unwrap()[0];
    assert_eq!(
        (invitation.remaining_uses, invitation.state),
        (0, InvitationState::Spent)
    );
}

#[test]
fn t_share_2_every_sync_boundary_replays_all_or_none() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    issue(&mut s, NAMED);
    park(s);
    let files = ["space"];
    let before = files.map(|name| dir.read(name));

    let mut s = dir.open();
    assert_eq!(s.role(B), None);
    let call = |s: &mut SpaceInstance| {
        s.invoke(
            &Crypto,
            session(B),
            &[2; 16],
            Redeem(NAMED.id, None),
            None,
            20,
        )
        .unwrap()
    };
    let result = call(&mut s);
    assert_eq!(committed(&result), 2);
    assert_joined(&s);
    park(s);
    let after = files.map(|name| dir.read(name));

    for synced in 0..=1 {
        for (index, name) in files.into_iter().enumerate() {
            dir.restore(
                name,
                if index < synced {
                    &after[index]
                } else {
                    &before[index]
                },
            );
        }

        let mut s = dir.open();
        if synced == 0 {
            assert_eq!(s.role(B), None);
            assert!(s.redemptions(A).unwrap().is_empty());
            assert_eq!(s.changes(A).unwrap().len(), 1);
            assert_eq!(s.invitations(A, 20).unwrap()[0].remaining_uses, 1);
        } else {
            assert_joined(&s);
        }
        assert_eq!(call(&mut s), result);
        assert_joined(&s);
        park(s);
    }
}

#[test]
fn t_share_2_reopened_issue_and_withdraw_recover_the_event_and_nonce() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    let verb = SpaceVerb::Invite(OPEN);
    let proof = review(&mut s, A, verb);

    let receipt = s
        .invoke(&Crypto, session(A), &[1; 16], verb, Some(&proof), 10)
        .unwrap();
    park(s);

    let mut s = dir.open();
    assert_eq!(
        s.invoke(&Crypto, session(A), &[1; 16], verb, None, 10)
            .unwrap(),
        receipt
    );
    refused(
        s.invoke(&Crypto, session(A), &[2; 16], verb, Some(&proof), 10)
            .unwrap(),
        Evidence,
    );

    let withdraw = |s: &mut SpaceInstance| {
        s.invoke(&Crypto, session(A), &[3; 16], Withdraw(OPEN.id), None, 15)
            .unwrap()
    };
    let receipt = withdraw(&mut s);
    assert_eq!(committed(&receipt), 2);
    park(s);

    let mut s = dir.open();
    assert_eq!(withdraw(&mut s), receipt);
    s.withdraw(session(A), &[4; 16], OPEN.id).unwrap();
    assert_eq!(
        committed(&reviewed(&mut s, A, 5, Grant(Principal(B), Reader))),
        4
    );
    park(s);
    assert_eq!(dir.open().role(B), Some(Reader));
}

#[test]
fn t_share_3_two_uses_in_every_serial_order() {
    for [first, second, third] in [
        [B, C, D],
        [B, D, C],
        [C, B, D],
        [C, D, B],
        [D, B, C],
        [D, C, B],
    ] {
        let dir = Fixture::new();
        let mut s = dir.create(SPACE, true);
        issue(&mut s, OPEN);
        let join = |s: &mut SpaceInstance, actor, event, now| {
            s.redeem(session(actor), &[event; 16], OPEN.id, OPEN.secret, now)
        };
        let result = join(&mut s, first, 1, 11);
        assert_eq!(
            result,
            Ok(Redeemed {
                role: Reader,
                root_instance: None
            })
        );
        assert_eq!(join(&mut s, first, 2, 12), result);
        assert_eq!(s.invitations(A, 12).unwrap()[0].remaining_uses, 1);
        assert_eq!(join(&mut s, second, 1, 13), result);
        assert_eq!(join(&mut s, third, 1, 14), Err(NotFound));
        assert_eq!(join(&mut s, first, 3, 15), result);
        assert_eq!(join(&mut s, first, 4, 100), result);
        assert_eq!(s.redemptions(A).unwrap().len(), 2);
        assert_eq!(s.changes(A).unwrap().len(), 3);
        assert_eq!(s.role(third), None);
    }
}

#[test]
fn t_share_3_revocation_and_root_redesignation_preserve_original_result() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    committed(&reviewed(&mut s, A, 1, Grant(Principal(B), Writer)));
    issue(&mut s, OPEN);
    issue(&mut s, NAMED);
    let mut store = s.into_store().unwrap();
    store.prepare_instances().unwrap();
    let root = Id::from_bytes([23; 32]);
    store
        .write(|writer| {
            writer.initialize_root(Some(A))?;
            writer.install_root_candidate(Instance {
                id: root,
                plan: PlanHash([1; 32]),
                owner: None,
                lineage: LineageId([5; 32]),
            })?;
            writer.set_root(Some(root))
        })
        .unwrap();
    drop(store);
    let mut s = dir.open();
    let call = |s: &mut SpaceInstance| {
        s.invoke(
            &Crypto,
            session(B),
            &[2; 16],
            Redeem(OPEN.id, OPEN.secret),
            None,
            20,
        )
        .unwrap()
    };
    let original = call(&mut s);
    assert_eq!(committed(&original), 4);
    let Disposition::Committed {
        result: Shown::Value(Value::Record(fields)),
        ..
    } = &original.disposition
    else {
        panic!("Missing redemption result")
    };
    assert_eq!(fields[&1], Value::Enum(Writer as u32));
    assert_eq!(fields[&2], Value::Ref(*root.as_bytes()));
    assert_eq!(
        s.redeem(session(B), &[2; 16], NAMED.id, None, 21),
        Err(NotFound)
    );
    s.withdraw(session(A), &[3; 16], OPEN.id).unwrap();
    committed(&reviewed(&mut s, A, 4, Revoke(Principal(B))));
    let mut store = s.into_store().unwrap();
    store.write(|writer| writer.set_root(None)).unwrap();
    drop(store);
    let mut s = dir.open();
    assert_eq!(call(&mut s), original);
    let fresh = s
        .invoke(
            &Crypto,
            session(B),
            &[6; 16],
            Redeem(OPEN.id, OPEN.secret),
            None,
            120,
        )
        .unwrap();
    let Disposition::Committed { result, .. } = fresh.disposition else {
        panic!()
    };
    assert!(
        matches!(original.disposition,Disposition::Committed{result:ref value,..} if *value==result)
    );
    assert_eq!(
        s.redeem(session(B), &[5; 16], OPEN.id, OPEN.secret, 120),
        Ok(Redeemed {
            role: Writer,
            root_instance: Some(*root.as_bytes())
        })
    );
    assert_eq!(s.role(B), None);
    assert_eq!(s.redemptions(A).unwrap().len(), 1);
    assert_eq!(s.invitations(A, 120).unwrap()[0].remaining_uses, 1);
    assert_eq!(s.changes(A).unwrap().last().unwrap().at, 7);
}

fn misses(s: &mut SpaceInstance, actor: Session, args: Invite<'_>, now: i64) {
    assert_eq!(s.invitation(actor, args.id, args.secret, now), None);
    let result = s
        .invoke(
            &Crypto,
            actor,
            &[95; 16],
            Redeem(args.id, args.secret),
            None,
            now,
        )
        .unwrap();
    assert_eq!(encode(result), encode(not_found(&[95; 16])));
}

#[test]
fn t_share_4_missing_inactive_and_inaccessible_targets_have_identical_refusals() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    let viewer = session(D);
    misses(&mut s, viewer, OPEN, 20);
    issue(&mut s, NAMED);
    issue(&mut s, OPEN);
    let before = s.store().authority_records().unwrap();
    for _ in 0..3 {
        assert_eq!(
            s.invitation(viewer, OPEN.id, OPEN.secret, 20),
            Some(InvitationPreview {
                role: Reader,
                note: "Welcome".into(),
                space_name: Some("Café".into()),
                inviter_name: Some("Renée".into()),
                issuer: A,
                expires_at_ms: 100,
                root_lineage: Some([5; 32])
            })
        );
        assert_eq!(s.role(D), None);
    }
    assert_eq!(s.store().authority_records().unwrap(), before);
    assert_eq!(s.invitations(A, 20).unwrap()[1].remaining_uses, 2);
    misses(&mut s, viewer, NAMED, 20);
    misses(
        &mut s,
        viewer,
        Invite {
            secret: None,
            ..OPEN
        },
        20,
    );
    misses(
        &mut s,
        viewer,
        Invite {
            secret: Some(&[7; 32]),
            ..OPEN
        },
        20,
    );
    misses(&mut s, viewer, OPEN, 100);
    s.withdraw(session(A), &[5; 16], NAMED.id).unwrap();
    misses(&mut s, session(B), NAMED, 21);
    for actor in [B, C] {
        s.redeem(session(actor), &[6; 16], OPEN.id, OPEN.secret, 22)
            .unwrap();
    }
    misses(&mut s, viewer, OPEN, 23);
    committed(&reviewed(&mut s, A, 7, SpaceVerb::Delete(SPACE)));
    misses(&mut s, session(B), OPEN, 23);
    park(s);
    misses(&mut dir.open(), viewer, OPEN, 23);
}

#[test]
fn t_share_5_secrets_stay_out_of_files_logs_and_receipts_and_are_space_bound() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    let verb = SpaceVerb::Invite(OPEN);
    let issued = reviewed(&mut s, A, 1, verb);
    committed(&issued);
    let preview = s.invitation(session(B), OPEN.id, OPEN.secret, 15).unwrap();
    let join = Redeem(OPEN.id, OPEN.secret);
    let joined = s
        .invoke(&Crypto, session(B), &[2; 16], join, None, 16)
        .unwrap();
    committed(&joined);
    let secret_free = |data: &[u8]| !data.windows(SECRET.len()).any(|window| window == SECRET);
    assert!(secret_free(
        format!("{verb:?}{join:?}{preview:?}{:?}", s.invitations(A, 20)).as_bytes()
    ));
    for bytes in [
        encode(issued),
        encode(joined),
        verb.arguments(),
        join.arguments(),
    ] {
        assert!(secret_free(&bytes));
    }
    park(s);
    for file in fs::read_dir(&dir.0).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            assert!(secret_free(&fs::read(&path).unwrap()), "{}", path.display());
        }
    }
    let digest = content_hash(
        &[
            b"commonfabric/invitation/secret\0".as_slice(),
            &SPACE,
            &OPEN.id,
            SECRET,
        ]
        .concat(),
    );
    drop(dir);
    let other = Fixture::new();
    let mut s = other.create([42; 32], true);
    issue(&mut s, OPEN);
    misses(
        &mut s,
        session(B),
        Invite {
            secret: Some(&digest),
            ..OPEN
        },
        20,
    );
    assert!(
        s.redeem(session(B), &[3; 16], OPEN.id, OPEN.secret, 20)
            .is_ok()
    );
}

#[test]
fn t_share_6_issuer_demotion_withdraws_only_its_invitations_at_the_same_position() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    committed(&reviewed(&mut s, A, 1, Grant(Principal(C), Owner)));
    issue(&mut s, OPEN);
    committed(&reviewed(&mut s, C, 2, SpaceVerb::Invite(NAMED)));
    committed(&reviewed(&mut s, C, 3, Grant(Principal(A), Writer)));
    assert_eq!(s.invitations(A, 10), Err(NotFound));
    committed(&reviewed(&mut s, C, 4, Grant(Principal(A), Owner)));
    park(s);
    let mut s = dir.open();
    let list = s.invitations(A, 20).unwrap();
    assert_eq!(
        list[0].withdrawn_at_position,
        Some(
            s.changes(A)
                .unwrap()
                .iter()
                .find(|c| c.subject == Principal(A) && c.after == Some(Writer))
                .unwrap()
                .at
        )
    );
    assert_eq!(list[1].state, InvitationState::Active);
    misses(&mut s, session(B), OPEN, 20);
    s.redeem(session(B), &[5; 16], NAMED.id, None, 20).unwrap();
    assert_eq!(s.role(B), Some(Writer));
}

#[test]
fn t_share_7_delegation_cannot_issue_preview_or_redeem_even_on_retries() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    let delegated = |actor| Session {
        acts_for: true,
        ..session(actor)
    };
    let args = SpaceVerb::Invite(NAMED);
    let proof = review(&mut s, A, args);
    let attempt = |s: &mut SpaceInstance| {
        s.invoke(&Crypto, delegated(A), &[1; 16], args, Some(&proof), 10)
            .unwrap()
    };
    refused(attempt(&mut s), Evidence);
    assert!(s.invitations(A, 10).unwrap().is_empty());
    s.invite(&Crypto, session(A), &[1; 16], NAMED, Some(&proof), 10)
        .unwrap();
    refused(attempt(&mut s), Evidence);
    for verb in [SpaceVerbId::Withdraw, SpaceVerbId::Redeem] {
        assert!(
            s.reviews()
                .issue_nonce(SPACE, verb, A, false, 10, 10)
                .is_err()
        );
    }
    misses(&mut s, delegated(B), NAMED, 20);
    s.redeem(session(B), &[95; 16], NAMED.id, None, 20).unwrap();
    misses(&mut s, delegated(B), NAMED, 20);
}

#[test]
fn t_share_8_recovery_and_pre_issue_backup_keep_the_whole_redemption() {
    let dir = Fixture::new();
    let input = |ingress| Input {
        actor: A,
        ingress,
        now_ms: 20,
        plan_hash: [0; 32],
        author: None,
    };
    let mut store = dir.create(SPACE, true).into_store().unwrap();
    recover(&mut store, 0, input(100)).unwrap();
    store.park().unwrap();
    let backup = dir.read("space");
    let mut s = dir.open();
    issue(&mut s, NAMED);
    let call = |s: &mut SpaceInstance| {
        s.invoke(
            &Crypto,
            session(B),
            &[1; 16],
            Redeem(NAMED.id, None),
            None,
            20,
        )
        .unwrap()
    };
    let receipt = call(&mut s);
    let mut store = s.into_store().unwrap();
    recover(&mut store, 0, input(101)).unwrap();
    let records = store.authority_records().unwrap();
    store.park().unwrap();
    for restore in [false, true] {
        if restore {
            dir.restore("space", &backup);
            dir.store().restore_authority(&records).unwrap();
        }
        let mut s = dir.open();
        assert_joined(&s);
        if !restore {
            assert_eq!(call(&mut s), receipt);
        }
        s.redeem(session(B), &[3; 16], NAMED.id, None, 200).unwrap();
        assert_joined(&s);
        park(s);
    }
}

fn clearance(user: &str) -> Clearance {
    Clearance::new(
        &make_principal(10, &[Atom::User(user.into())]),
        &[],
        MemoPosition::default(),
    )
}

fn label(names: &[&str]) -> FactoredLabel {
    FactoredLabel::new(
        Label {
            confidentiality: vec![
                names
                    .iter()
                    .map(|name| Atom::User((*name).into()))
                    .collect(),
            ],
            ..Default::default()
        },
        vec![],
    )
    .unwrap()
}

#[test]
fn t_share_9_senders_see_only_their_own_outcomes_and_explicitly_named_rows() {
    let dir = Fixture::new();
    let mut s = dir.create(A.0, false);
    refused(reviewed(&mut s, A, 1, Grant(Everyone, Sender)), Guard);
    refused(reviewed(&mut s, A, 2, SpaceVerb::Invite(NAMED)), Guard);
    assert!(!admit_sender_verb(Sender, Some(Sender), false));
    park(s);
    let mut s = dir.open();
    committed(&reviewed(&mut s, A, 3, Grant(Everyone, Sender)));
    for (actor, name, other) in [(B, "b", C), (C, "c", B)] {
        assert_eq!(s.role(actor), Some(Sender));
        assert!(s.admits_verb(actor, Some(Sender)));
        for declaration in [None, Some(Reader), Some(Writer), Some(Owner)] {
            assert!(!s.admits_verb(actor, declaration));
        }
        assert!(!admits_message(
            s.role(actor),
            SpaceMessageKind::Subscribe,
            true
        ));
        assert!(may_read_outcome(actor, actor));
        assert!(!may_read_outcome(actor, other));
        let access = clearance(name);
        let sees = |row: &FactoredLabel| {
            sender_may_read_row(
                Sender,
                RowViewer {
                    user: name,
                    clearance: &access,
                },
                row,
            )
        };
        assert!(sees(&label(&[name, "a"])));
        assert!(!sees(&FactoredLabel::default()));
        let restricted = FactoredLabel::new(
            Label {
                confidentiality: vec![vec![Atom::User(name.into())], vec![Atom::User("a".into())]],
                ..Default::default()
            },
            vec![],
        )
        .unwrap();
        assert!(!sees(&restricted));
        let visible = |rows: &[FactoredLabel]| {
            rows.iter()
                .filter(|row| sees(row))
                .cloned()
                .collect::<Vec<_>>()
        };
        let own = label(&[name, "a"]);
        let hidden = label(&["a", if other == B { "b" } else { "c" }]);
        let read = |row: Option<&FactoredLabel>| {
            s.check_row_read(
                actor,
                RowViewer {
                    user: name,
                    clearance: &access,
                },
                row,
            )
        };
        assert_eq!(read(Some(&own)), Ok(()));
        assert_eq!(read(Some(&hidden)), Err(NotFound));
        assert_eq!(read(Some(&hidden)), read(None));
        assert_eq!(
            visible(std::slice::from_ref(&own)),
            visible(&[own.clone(), hidden])
        );
        assert_eq!(
            s.check_sender_commit(actor, Some(Sender), [&own], |owner, row| owner == A
                && clearance("a").allows(row)),
            Ok(())
        );
    }
    assert!(s.admits_verb(A, None));
    assert!(admit_sender_verb(Reader, None, true));
    assert!(admit_sender_verb(Writer, None, true));
}

#[test]
fn a_write_needs_the_role_for_its_scope_or_the_declared_role() {
    use commonfabric_core_exec::space_instance::needed_role;
    use commonfabric_core_ir::plan::Scope::{PerSession, PerSpace, PerUser};
    for declared in [None, Some(Owner), Some(Sender)] {
        assert_eq!(needed_role(PerSession, declared), None);
        assert_eq!(needed_role(PerUser, declared), declared.or(Some(Reader)));
        assert_eq!(needed_role(PerSpace, declared), declared.or(Some(Writer)));
    }
}

#[test]
fn t_share_13_demoted_owner_is_refused_at_commit() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    committed(&reviewed(&mut s, A, 1, Grant(Principal(C), Owner)));
    assert!(s.admits_verb(C, Some(Owner)));
    committed(&reviewed(&mut s, A, 2, Grant(Principal(C), Writer)));
    assert!(!s.admits_verb(C, Some(Owner)));
    assert_eq!(
        s.check_sender_commit(C, Some(Owner), [], |_, _| true),
        Err(ReasonClass::Role(Owner))
    );
}

#[test]
fn t_share_10_every_write_needs_a_current_owner_at_commit() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    committed(&reviewed(&mut s, A, 1, Grant(Everyone, Sender)));
    committed(&reviewed(&mut s, A, 2, Grant(Principal(C), Owner)));
    let a = label(&["a"]);
    let c = label(&["c"]);
    let private = label(&["b"]);
    let readable = |owner, row: &FactoredLabel| match owner {
        A => clearance("a").allows(row),
        C => clearance("c").allows(row),
        _ => panic!("Expected a current owner"),
    };
    assert_eq!(
        s.check_sender_commit(B, Some(Sender), [&a, &c], readable),
        Ok(())
    );
    assert_eq!(
        s.check_sender_commit(B, Some(Sender), [&a, &private], readable),
        Err(Policy)
    );
    // A sender does not learn that the space has such an act.
    for declared in [None, Some(Owner)] {
        assert_eq!(
            s.check_sender_commit(B, declared, [&a], readable),
            Err(NotFound)
        );
    }
    assert!(s.admits_verb(B, Some(Sender)));
    committed(&reviewed(&mut s, A, 3, Grant(Principal(C), Reader)));
    assert_eq!(
        s.check_sender_commit(B, Some(Sender), [&c], readable),
        Err(Policy)
    );
    assert_eq!(s.check_sender_commit(A, None, [&private], readable), Ok(()));
}

#[test]
fn t_share_10_saturated_sender_capacity_and_rates_leave_member_slots_available() {
    let dir = Fixture::new();
    let mut s = dir.create(SPACE, true);
    committed(&reviewed(&mut s, A, 1, Grant(Everyone, Sender)));
    let mut queue = SenderQueueQuota::new(
        QueueLimits {
            slots: 2,
            per_principal_per_second: 1,
        },
        QueueLimits {
            slots: 1,
            per_principal_per_second: 2,
        },
    );
    let b = queue.admit(s.role(B).unwrap(), B, 10).unwrap();
    assert_eq!(queue.admit(Sender, B, 10).unwrap_err(), Busy);
    let _c = queue.admit(Sender, C, 10).unwrap();
    assert_eq!(queue.admit(Sender, D, 10).unwrap_err(), Busy);
    let member = queue.admit(s.role(A).unwrap(), A, 10).unwrap();
    committed(&reviewed(&mut s, A, 2, Grant(Principal(B), Writer)));
    drop(member);
    let _writer = queue.admit(s.role(B).unwrap(), B, 10).unwrap();
    drop(b);
    let d = queue.admit(Sender, D, 10).unwrap();
    drop(d);
    assert_eq!(queue.admit(Sender, D, 11).unwrap_err(), Busy);
    let _next = queue.admit(Sender, D, 1000).unwrap();
}

#[test]
fn t_share_8_conflicting_restore_history_is_rejected() {
    let dir = Fixture::new();
    park(dir.create(SPACE, true));
    let backup = dir.read("space");
    let mut s = dir.open();
    issue(&mut s, OPEN);
    park(s);
    dir.restore("space", &backup);
    let mut store = dir.store();
    assert!(store.restore_authority(&[]).is_err());
}

#[test]
fn the_write_scope_sets_the_default_role_and_the_declaration_overrides_it() {
    use commonfabric_core_exec::space_instance::needed_role;
    use commonfabric_core_ir::plan::Scope::*;
    assert_eq!(needed_role(PerSession, None), None);
    assert_eq!(needed_role(PerUser, None), Some(Reader));
    assert_eq!(needed_role(PerSpace, None), Some(Writer));
    for role in [Sender, Owner] {
        assert_eq!(needed_role(PerSession, Some(role)), None);
        assert_eq!(needed_role(PerUser, Some(role)), Some(role));
        assert_eq!(needed_role(PerSpace, Some(role)), Some(role));
    }
}
