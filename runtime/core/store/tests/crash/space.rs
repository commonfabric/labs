//! Tears down the writer between staging the reviewed grant and replying.

use super::{child_directory, kill_test_at};
use crate::{
    binding::Store,
    events::{
        Admission, AdmissionConfig, EventTarget, IngressReservations, PrincipalId, ReadAdmission,
    },
    log::EventOutcome,
    members::{Evidence, Role, Subject},
    park::fault,
    schema::Value,
    sequencer::{BatchLimits, BatchOptions, EventOverlay, Sequencer},
    space::{ReviewNonce, SpaceEvent, Surface, VerifiedReview},
};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const SENDER: PrincipalId = PrincipalId([2; 32]);
const GRANT: EventTarget = EventTarget {
    instance: [3; 32],
    handler: 1,
    owning_row: None,
};
const NONCE: ReviewNonce = ReviewNonce {
    nonce: [4; 32],
    space: [5; 32],
    principal: OWNER,
    verb: GRANT.handler,
    expires_at_ms: 200,
};

#[test]
fn reviewed_grant_and_receipt_recover_together() {
    for (point, committed) in [
        ("before batch commit", false),
        ("during WAL write", false),
        ("after batch sync", true),
    ] {
        let directory = tempfile::tempdir().unwrap();
        kill_test_at("crash_tests::space::grant_child", directory.path(), point);
        let store = Store::open(directory.path().join("space.sqlite")).unwrap();
        let receipt = store.space_receipt(OWNER, GRANT, b"grant").unwrap();
        assert_eq!(receipt.is_some(), committed, "{point}");
        assert_eq!(
            store.review_nonce(NONCE.nonce, 100).unwrap().is_none(),
            committed,
            "{point}"
        );
        let me = store.members().me(SENDER);
        assert_eq!(me.is_some(), committed, "{point}");
        let changes = store.member_changes().unwrap();
        assert_eq!(changes.len(), 1 + usize::from(committed), "{point}");
        if let Some(me) = me {
            assert_eq!(me.role, Role::Sender);
            assert_eq!(me.personal.unwrap().id, changes[1].entry_id);
        }
    }
}

#[test]
#[ignore = "child entry point for process-kill recovery"]
fn grant_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let mut store = Store::open(directory.join("space.sqlite")).unwrap();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    store.issue_review_nonce(NONCE, 99).unwrap();
    let config = AdmissionConfig::default();
    let block = IngressReservations::open(&mut store, config.block_size, 0, |_| Ok(()))
        .unwrap()
        .take_block(&mut store)
        .unwrap();
    let Some(Admission::New(admission)) = ReadAdmission::open(&store, config, block)
        .unwrap()
        .admit(OWNER, GRANT, Some(b"grant".to_vec()), 100, 100)
        .unwrap()
    else {
        panic!("Expected fresh admission");
    };
    let event = SpaceEvent {
        signer: None,
        admission: &admission,
        space: NONCE.space,
        arguments_digest: [6; 32],
        now_ms: 100,
        review: Some(VerifiedReview {
            nonce: NONCE.nonce,
            evidence: Evidence {
                digest: [7; 32],
                surface: Surface::Shell,
            },
        }),
        provenance: None,
    };
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    fault::arm();
    seq.submit_space(
        &event,
        EventOverlay::new(EventOutcome::Accepted(vec![])),
        BatchOptions::default(),
        |tx| {
            let verb =
                crate::schema::admin::SpaceVerb::Grant(Subject::Principal(SENDER), Role::Sender);
            let shown = commonfabric_core_kernel::trusted::interaction::Act {
                space: NONCE.space,
                verb: GRANT.handler,
                terms: verb.arguments(),
            };
            tx.set_member(
                crate::space::Permitted::check(NONCE.space, verb, Some(Role::Owner), &[shown])
                    .unwrap(),
            )?;
            Ok(Value::Unit.into())
        },
    )
    .unwrap();
    panic!("Missed the crash point");
}
