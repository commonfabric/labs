//! Exercises the production admission and batch paths with disk and memory pagers.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{fs, path::Path};

use commonfabric_core_identity::{
    Delegation, Kind, MAX_DELEGATION_CHAIN_LEN, Revocation, Scope, SigningKey, Target,
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{InputId, LineageId, PlanHash},
};
use commonfabric_core_store::{
    binding::{Error, Result, Store},
    events::{
        Admission, AdmissionConfig, AdmittedEvent, EventAdmission, EventTarget,
        IngressReservations, PrincipalId, ReadAdmission,
    },
    history::{Branch, recover_event, undo_event},
    instances::{Binding, Instance, Labeled, Source},
    invitations::{self, PresentedDigest, Settings, State},
    labels::LabelStore,
    log::{EventOutcome, RefusalReason, read_batch},
    members::{Cause, Evidence, Role, Subject},
    names,
    outbox::Outbox,
    schema::{
        Value,
        outcome::{Disposition, Minted, ReasonClass, Shown},
    },
    sequencer::{BatchLimits, BatchOptions, EventOverlay, Sequencer},
    space::{
        AdminChange, Genesis, Provenance, ReviewNonce, SpaceEvent, SpaceResult, SpaceTransaction,
        Surface, VerifiedReview, leases::Step,
    },
};
use rusqlite::Connection;

const OWNER: PrincipalId = PrincipalId([1; 32]);
const USER: PrincipalId = PrincipalId([2; 32]);
const SPACE: [u8; 32] = [3; 32];
const SECRET: &[u8] = b"unique invitation secret 0ac5912f40";
const INV: [u8; 16] = [7; 16];

fn target(verb: u32) -> EventTarget {
    EventTarget {
        instance: [4; 32],
        handler: verb,
        owning_row: None,
    }
}

fn admit(store: &mut Store, actor: PrincipalId, verb: u32, key: u8) -> Admission {
    let config = AdmissionConfig::default();
    let block = IngressReservations::open(store, config.block_size, 0, |_| Ok(()))
        .unwrap()
        .take_block(store)
        .unwrap();
    ReadAdmission::open(store, config, block)
        .unwrap()
        .admit(actor, target(verb), Some(vec![key]), 100, 100)
        .unwrap()
        .unwrap()
}

fn fresh(store: &mut Store, actor: PrincipalId, verb: u32, key: u8) -> AdmittedEvent {
    let Admission::New(admission) = admit(store, actor, verb, key) else {
        panic!("Expected fresh admission")
    };
    admission
}

fn event(admission: &AdmittedEvent) -> SpaceEvent<'_> {
    SpaceEvent {
        signer: None,
        admission,
        space: SPACE,
        arguments_digest: [6; 32],
        now_ms: 100,
        review: None,
        provenance: None,
    }
}

fn review(store: &mut Store, admission: &AdmittedEvent, n: u8) -> VerifiedReview {
    store
        .issue_review_nonce(
            ReviewNonce {
                nonce: [n; 32],
                principal: admission.principal(),
                space: SPACE,
                verb: admission.target().handler,
                expires_at_ms: 100,
            },
            99,
        )
        .unwrap();
    VerifiedReview {
        nonce: [n; 32],
        evidence: Evidence {
            digest: [n + 1; 32],
            surface: Surface::Terminal,
        },
    }
}

fn submit(
    store: &mut Store,
    call: &SpaceEvent<'_>,
    apply: impl FnOnce(&SpaceTransaction<'_, '_>) -> Result<SpaceResult>,
) -> Result<()> {
    let mut seq = Sequencer::open(store, BatchLimits::default())?;
    seq.store().take_work();
    let proof = commonfabric_core_store::signers::SignedBy {
        key: [6; 1952],
        signature: commonfabric_core_store::log::LoggedSignature::new(
            &[8; commonfabric_core_identity::SIGNATURE_LEN],
        )
        .unwrap(),
    };
    let signed = SpaceEvent {
        signer: Some(&proof),
        ..*call
    };
    let report = seq.submit_space(
        &signed,
        EventOverlay::new(EventOutcome::Accepted(vec![])),
        BatchOptions::default(),
        apply,
    )?;
    let work = seq.store().take_work();
    assert_eq!(work.transactions, 1);
    assert_eq!(report.accepted, 1);
    let (ingress, outcome) = &report.outcomes[0];
    assert_eq!(*ingress, call.admission.ingress());
    let batch = store
        .reader()?
        .read(|s| read_batch(s, report.durable.generation, report.durable.batch))?
        .unwrap();
    assert_eq!(batch.events[0].outcome, *outcome);
    assert_eq!(batch.events[0].signature.as_ref(), Some(&proof.signature));
    let id = batch.events[0].signer_id.unwrap();
    assert_eq!(
        store.read(|s| commonfabric_core_store::signers::by_id(s, id))?,
        Some(proof.key)
    );
    let EventOutcome::Invocation {
        receipt,
        applied: true,
    } = outcome
    else {
        panic!("Missing receipt")
    };
    let recorded = store.space_receipt(
        call.admission.principal(),
        call.admission.target(),
        receipt.event.as_deref().unwrap(),
    )?;
    assert_eq!(recorded.as_ref(), Some(receipt.as_ref()));
    Ok(())
}

fn owner(store: &mut Store) {
    store
        .initialize_space(Genesis {
            space_id: SPACE,
            first_owner: OWNER,
            created_at_ms: 0,
            root_lineage: None,
        })
        .unwrap();
}

fn fail_batches(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE INSERT ON batch_log BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    db
}

fn resume(db: Connection) {
    db.execute_batch("DROP TRIGGER stop").unwrap();
}

use commonfabric_core_store::{
    schema::admin::{Invite, SpaceVerb},
    space::Permitted,
};

fn permit(verb: SpaceVerb<'_>) -> Permitted<'_> {
    let act = commonfabric_core_kernel::trusted::interaction::Act {
        space: SPACE,
        verb: verb.id() as u32,
        terms: verb.arguments(),
    };
    Permitted::check(SPACE, verb, Some(Role::Owner), &[act]).unwrap()
}

fn absent(store: &Store, admission: &AdmittedEvent, key: u8) {
    assert_eq!(
        store
            .space_receipt(admission.principal(), admission.target(), &[key])
            .unwrap(),
        None
    );
    assert_eq!(store.event_provenance(admission.ingress()).unwrap(), None);
}

#[test]
fn the_review_and_the_live_and_durable_acl_follow_the_batch_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let subject = Subject::Principal(USER);
    let first = fresh(&mut store, OWNER, 1, 1);
    let proof = review(&mut store, &first, 1);
    let mut call = event(&first);
    call.review = Some(proof);
    let db = fail_batches(&path);
    let grant = |tx: &SpaceTransaction<'_, '_>| {
        tx.set_member(permit(SpaceVerb::Grant(subject, Role::Sender)))?;
        Ok(Value::Unit.into())
    };
    assert!(submit(&mut store, &call, grant).is_err());
    absent(&store, &first, 1);
    assert_eq!(store.members().entry(subject), None);
    assert_eq!(store.member_changes().unwrap().len(), 1);
    assert!(store.review_nonce(proof.nonce, 100).unwrap().is_some());
    resume(db);
    submit(&mut store, &call, grant).unwrap();
    let me = store.members().me(USER).unwrap();
    assert_eq!(me.role, Role::Sender);
    assert!(me.from_own_entry);
    let id = me.personal.unwrap().id;
    let change = store.member_changes().unwrap()[1];
    assert_eq!(
        (change.actor, change.entry_id, change.cause, change.evidence),
        (Some(OWNER), id, Cause::Grant, Some(proof.evidence))
    );
    assert_eq!(store.review_nonce(proof.nonce, 100).unwrap(), None);
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    assert!(matches!(
        admit(&mut store, OWNER, 1, 1),
        Admission::Redelivery { .. }
    ));
    assert_eq!(store.members().entry(subject).unwrap().id, id);
    let next = fresh(&mut store, OWNER, 1, 2);
    let mut call = event(&next);
    call.review = Some(proof);
    assert!(submit(&mut store, &call, grant).is_err());
    absent(&store, &next, 2);
    call.review = Some(review(&mut store, &next, 2));
    submit(&mut store, &call, |tx| {
        tx.set_member(permit(SpaceVerb::Grant(subject, Role::Writer)))?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    assert_eq!(store.members().entry(subject).unwrap().id, id);
    let revoke = fresh(&mut store, OWNER, 2, 3);
    let mut call = event(&revoke);
    call.review = Some(review(&mut store, &revoke, 3));
    submit(&mut store, &call, |tx| {
        tx.set_member(permit(SpaceVerb::Revoke(subject)))?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    let again = fresh(&mut store, OWNER, 1, 4);
    let mut call = event(&again);
    call.review = Some(review(&mut store, &again, 4));
    submit(&mut store, &call, grant).unwrap();
    assert_ne!(store.members().entry(subject).unwrap().id, id);
    let leave = fresh(&mut store, USER, 3, 5);
    submit(&mut store, &event(&leave), |tx| {
        tx.leave()?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    assert_eq!(store.members().me(USER), None);
    let changes = store.member_changes().unwrap();
    assert_eq!(changes.len(), 6);
    assert_eq!(
        (changes[3].cause, changes[3].before, changes[3].after),
        (Cause::Revoke, Some(Role::Writer), None)
    );
    assert_eq!(changes[5].cause, Cause::Leave);
}

fn files(dir: &Path) -> Vec<String> {
    let mut paths = vec![];
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET));
        paths.push(path.file_name().unwrap().to_str().unwrap().to_owned());
    }
    paths.sort();
    paths
}

fn invitation_round_trip(store: &mut Store, path: Option<&Path>) {
    owner(store);
    let invite = fresh(store, OWNER, 5, 1);
    let mut call = event(&invite);
    call.review = Some(review(store, &invite, 8));
    let digest = invitations::digest(SPACE, INV, SECRET);
    call.arguments_digest = digest;
    let issue = |tx: &SpaceTransaction<'_, '_>| {
        tx.invite(
            permit(SpaceVerb::Invite(Invite {
                id: INV,
                role: Role::Writer,
                addressee: None,
                max_uses: 2,
                expires_at_ms: 200,
                note: "Join us",
                space_name: None,
                inviter_name: None,
                secret: Some(SECRET),
            })),
            Settings {
                invitation_by_secret: true,
                max_lifetime_ms: 200,
            },
        )?;
        Ok(Value::Unit.into())
    };
    if let Some(path) = path {
        let db = fail_batches(path);
        assert!(submit(store, &call, issue).is_err());
        absent(store, &invite, 1);
        assert!(
            invitations::invitations(store, OWNER, 100)
                .unwrap()
                .is_empty()
        );
        resume(db);
    }
    submit(store, &call, issue).unwrap();
    let join = fresh(store, USER, 8, 2);
    let mut call = event(&join);
    call.arguments_digest = digest;
    let redeem = |tx: &SpaceTransaction<'_, '_>| {
        let result = tx.redeem(INV, PresentedDigest::new(SPACE, INV, SECRET))?;
        Ok(Value::Enum(result.role as u32).into())
    };
    assert!(
        submit(store, &call, |tx| {
            tx.redeem(INV, PresentedDigest::new(SPACE, INV, &digest))?;
            Ok(Value::Unit.into())
        })
        .is_err()
    );
    if let Some(path) = path {
        let db = fail_batches(path);
        assert!(submit(store, &call, redeem).is_err());
        absent(store, &join, 2);
        assert!(invitations::redemptions(store, OWNER).unwrap().is_empty());
        assert_eq!(store.members().me(USER), None);
        assert_eq!(
            invitations::invitations(store, OWNER, 100).unwrap()[0].remaining_uses,
            2
        );
        resume(db);
    }
    submit(store, &call, redeem).unwrap();
    let withdraw = fresh(store, OWNER, 7, 3);
    submit(store, &event(&withdraw), |tx| {
        tx.withdraw(INV)?;
        Ok(Value::Unit.into())
    })
    .unwrap();
    let repeat = fresh(store, USER, 8, 4);
    submit(store, &event(&repeat), redeem).unwrap();
    assert_eq!(store.members().me(USER).unwrap().role, Role::Writer);
    assert_eq!(
        store.member_changes().unwrap()[1].cause,
        Cause::Redemption(INV)
    );
    assert_eq!(invitations::redemptions(store, OWNER).unwrap().len(), 1);
    assert_eq!(
        invitations::invitations(store, OWNER, 100).unwrap()[0].state,
        State::Withdrawn
    );
}

#[test]
fn an_open_invitation_leaves_only_a_digest_in_the_database_and_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    invitation_round_trip(&mut store, Some(&path));
    let admission = EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap();
    let store = Outbox::open(admission).unwrap().into_store();
    assert_eq!(
        files(dir.path()),
        [
            "space.sqlite",
            "space.sqlite-shm",
            "space.sqlite-synced",
            "space.sqlite-wal"
        ]
    );
    store.park().unwrap();
    assert_eq!(files(dir.path()), ["space.sqlite", "space.sqlite-synced"]);
    let mut store = Store::open(&path).unwrap();
    for (actor, verb, key) in [(OWNER, 5, 1), (USER, 8, 2), (OWNER, 7, 3), (USER, 8, 4)] {
        assert!(matches!(
            admit(&mut store, actor, verb, key),
            Admission::Redelivery { .. }
        ));
    }
}

#[test]
fn memory_readers_share_a_private_deployment_database_without_files() {
    if std::env::var_os("CF_MEMORY_STORE_CHILD").is_none() {
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "memory_readers_share_a_private_deployment_database_without_files",
            ])
            .current_dir(dir.path())
            .env("TMPDIR", dir.path())
            .env("SQLITE_TMPDIR", dir.path())
            .env("CF_MEMORY_STORE_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success());
        assert!(files(dir.path()).is_empty());
        return;
    }
    let mut store = Store::open_in_memory().unwrap();
    let other = Store::open_in_memory().unwrap();
    invitation_round_trip(&mut store, None);
    assert!(other.members().me(USER).is_none());
    assert_eq!(store.wal_bytes().unwrap(), 0);
    assert_eq!(store.take_work().bytes_written, 0);
    LabelStore::open(&store).unwrap();
    store.prepare_instances().unwrap();
    store
        .relation_reader()
        .unwrap()
        .read(|s| {
            assert_eq!(s.image_positions()?.batch, 4);
            Ok(())
        })
        .unwrap();
    follow::memory_round_trip();
    assert!(files(Path::new(".")).is_empty());
    store.park().unwrap();
    other.park().unwrap();
}

#[test]
fn lifecycle_writes_and_full_receipts_roll_back_together_and_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    store.prepare_instances().unwrap();
    let mut copy = Store::open_in_memory().unwrap();
    owner(&mut copy);
    copy.prepare_instances().unwrap();
    let id = Id::from_bytes([5; 32]);
    let instance = Instance {
        id,
        owner: None,
        plan: PlanHash([6; 32]),
        lineage: LineageId([7; 32]),
    };
    let binding = |n| Binding {
        source: Source::Value(Labeled {
            value: Value::Int(n),
            label: 0,
        }),
        fields: Default::default(),
        allow_skip: false,
    };
    let proof = Provenance {
        delegate: USER,
        delegation_ids: vec![[9; 16], [3; 16]],
    };
    let minted = Minted {
        site: [8; 32],
        ordinal: 2,
        place: None,
        id: *id.as_bytes(),
    };
    let step = EventOutcome::Accepted(vec![1, 2, 3]);
    for verb in [9, 10, 13, 14, 15, 11, 12] {
        let key = verb as u8;
        let admission = fresh(&mut store, OWNER, verb, key);
        let mut call = event(&admission);
        call.provenance = Some(&proof);
        let execute = |tx: &SpaceTransaction<'_, '_>| {
            let writer = tx.writer;
            let change = match verb {
                9 => {
                    writer.create_instance(instance, &[(InputId(1), binding(1))].into())?;
                    AdminChange::Instantiate {
                        id: *id.as_bytes(),
                        lineage: instance.lineage.0,
                        root: false,
                        delegate: Some(USER),
                    }
                }
                10 => {
                    writer.rebind(id, InputId(1), &binding(2))?;
                    AdminChange::Bind {
                        instance: *id.as_bytes(),
                        input: 1,
                    }
                }
                13 => {
                    writer.fork_branch(42, 0)?;
                    writer.fork_branch(43, 0)?;
                    AdminChange::Branch { id: 42, base: 0 }
                }
                14 => {
                    writer.record_merge_replay(42, 1, &step)?;
                    writer.discard_branch(42)?;
                    AdminChange::Merge(42)
                }
                15 => {
                    writer.discard_branch(43)?;
                    AdminChange::Discard(43)
                }
                11 => {
                    writer.remove_owned(id)?;
                    AdminChange::Remove(*id.as_bytes())
                }
                12 => AdminChange::Forget(instance.lineage.0),
                _ => unreachable!(),
            };
            tx.record_admin(change)?;
            Ok(SpaceResult {
                result: Shown::Value(Value::Int(verb.into())),
                minted: if verb == 9 {
                    vec![minted.clone()]
                } else {
                    vec![]
                },
            })
        };
        let before = store.admin_changes(0).unwrap();
        let db = fail_batches(&path);
        assert!(submit(&mut store, &call, execute).is_err());
        absent(&store, &admission, key);
        assert_eq!(store.admin_changes(0).unwrap(), before);
        assert_eq!(
            store.merge_replay(42, 1).unwrap().is_some(),
            matches!(verb, 15 | 11 | 12)
        );
        if verb == 9 {
            assert_eq!(
                store.reader().unwrap().read(|s| s.instance(id)).unwrap(),
                None
            );
        }
        if verb == 10 {
            assert_eq!(
                store.reader().unwrap().read(|s| s.bindings(id)).unwrap()[&InputId(1)],
                binding(1)
            );
        }
        if verb == 13 {
            assert!(Branch::open(&store, OWNER, 42).is_err());
        }
        if verb == 14 {
            Branch::open(&store, OWNER, 42).unwrap();
        }
        if verb == 15 {
            Branch::open(&store, OWNER, 43).unwrap();
        }
        resume(db);
        submit(&mut store, &call, execute).unwrap();
        assert_eq!(store.admin_changes(0).unwrap().len(), before.len() + 1);
        store
            .read(|snapshot| {
                Sequencer::open(&mut copy, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    before.len() as u64 + 1,
                    &mut |_, _, _| panic!("unexpected pattern event"),
                    BatchOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(
            copy.admin_changes(0).unwrap(),
            store.admin_changes(0).unwrap()
        );
        assert_eq!(
            copy.read(|s| s.instance(id)).unwrap(),
            store.read(|s| s.instance(id)).unwrap()
        );
        if matches!(verb, 9 | 10) {
            assert_eq!(
                copy.read(|s| s.bindings(id)).unwrap(),
                store.read(|s| s.bindings(id)).unwrap()
            );
        }
        assert_eq!(
            copy.merge_replay(42, 1).unwrap(),
            store.merge_replay(42, 1).unwrap()
        );
        assert_eq!(
            store
                .event_provenance(admission.ingress())
                .unwrap()
                .as_ref(),
            Some(&proof)
        );
        store.park().unwrap();
        store = Store::open(&path).unwrap();
        let Admission::Redelivery { ingress, outcome } = admit(&mut store, OWNER, verb, key) else {
            panic!("Lost receipt")
        };
        assert_eq!(
            store.event_provenance(ingress).unwrap().as_ref(),
            Some(&proof)
        );
        let receipt = store
            .space_receipt(OWNER, target(verb), &[key])
            .unwrap()
            .unwrap();
        assert_eq!(
            EventOutcome::decode(&outcome).unwrap(),
            EventOutcome::Invocation {
                receipt: Box::new(receipt.clone()),
                applied: true
            }
        );
        let Disposition::Committed {
            minted: ids,
            result,
            ..
        } = receipt.disposition
        else {
            panic!("Not committed")
        };
        assert_eq!(result, Shown::Value(Value::Int(verb.into())));
        if verb == 9 {
            assert_eq!(ids, std::slice::from_ref(&minted));
        }
        assert!(
            store
                .space_receipt(USER, target(verb), &[key])
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(store.merge_replay(42, 1).unwrap(), Some(step));
    assert!(Branch::open(&store, OWNER, 42).is_err());
    assert!(Branch::open(&store, OWNER, 43).is_err());
    assert!(store.write(|w| w.fork_branch(42, 0)).is_err());
    store.park().unwrap();
    assert_eq!(files(dir.path()), ["space.sqlite", "space.sqlite-synced"]);
}

/// The history records neither the opening of a lease nor the state of the
/// outbox, so the copy has only the request that the pattern made.
#[test]
fn a_copy_replays_each_step_of_a_lease_from_the_history() {
    const REQUEST: [u8; 32] = [9; 32];
    let dir = tempfile::tempdir().unwrap();
    let [path, copied] = ["space.sqlite", "copy.sqlite"].map(|name| dir.path().join(name));
    let [mut store, mut copy] = [&path, &copied].map(|path| {
        let mut store = Store::open(path).unwrap();
        owner(&mut store);
        let admission = EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(()));
        let store = Outbox::open(admission.unwrap()).unwrap().into_store();
        Connection::open(path)
            .unwrap()
            .execute(
                "INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,principal,
                    expires_at_ms,state,binding)
                 VALUES(?,1,zeroblob(32),'private words',zeroblob(32),0,?,9000,1,x'00')",
                rusqlite::params![REQUEST, OWNER.0],
            )
            .unwrap();
        store
    });
    assert!(store.write(|w| w.open_lease(REQUEST)).unwrap());
    let [first, second] = [PrincipalId([11; 32]), PrincipalId([12; 32])];
    let steps = [
        Step::Claim {
            by: first,
            for_ms: 1,
        },
        Step::Claim {
            by: second,
            for_ms: 100,
        },
        Step::Renew {
            by: second,
            for_ms: 200,
        },
        Step::Report {
            by: second,
            message: "half".into(),
            label: 0,
        },
        Step::Settle {
            by: second,
            result: b"done".to_vec(),
            label: 0,
        },
        Step::Remove,
    ];
    let last = steps.len() as u64;
    for (batch, step) in (1..).zip(steps) {
        if batch == last {
            // The pattern that asked has applied the answer. The copy does
            // not learn this from the history.
            Connection::open(&path)
                .unwrap()
                .execute_batch(
                    "UPDATE outbox SET state=3;
                     INSERT INTO outbox_responses SELECT idempotency_key,1,'done',0 FROM outbox;",
                )
                .unwrap();
        }
        let admission = fresh(&mut store, OWNER, 28, batch as u8);
        // A step has the time of its event.
        let call = SpaceEvent {
            now_ms: 100 + 10 * batch as i64,
            ..event(&admission)
        };
        Sequencer::open(&mut store, BatchLimits::default())
            .unwrap()
            .submit_space(
                &call,
                EventOverlay::new(EventOutcome::Accepted(vec![])),
                BatchOptions::default(),
                |tx| {
                    assert!(tx.step_lease(REQUEST, step)?, "step {batch}");
                    Ok(Value::Bool(true).into())
                },
            )
            .unwrap();
        store
            .read(|snapshot| {
                Sequencer::open(&mut copy, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    batch,
                    &mut |_, _, _| panic!("unexpected pattern event"),
                    BatchOptions::default(),
                )
            })
            .unwrap();
        let leases = store.read(|s| s.leases(OWNER)).unwrap();
        assert_eq!(leases.len(), usize::from(batch < last));
        assert_eq!(copy.read(|s| s.leases(OWNER)).unwrap(), leases);
        let lease = store.read(|s| s.lease(OWNER, REQUEST)).unwrap();
        assert_eq!(copy.read(|s| s.lease(OWNER, REQUEST)).unwrap(), lease);
    }
    for path in [path, copied] {
        let payload: Vec<u8> = Connection::open(path)
            .unwrap()
            .query_row("SELECT payload FROM outbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(payload, b"");
    }
}

#[test]
fn undo_and_delegated_recovery_share_the_history_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    let admission = fresh(&mut store, OWNER, 6, 1);
    let mut call = event(&admission);
    let proof = Provenance {
        delegate: USER,
        delegation_ids: vec![[9; 16]],
    };
    call.provenance = Some(&proof);
    let db = fail_batches(&path);
    assert!(recover_event(&mut store, 0, &call, |_| Value::Int(1).into()).is_err());
    absent(&store, &admission, 1);
    resume(db);
    assert_eq!(
        recover_event(&mut store, 0, &call, |_| Value::Int(1).into())
            .unwrap()
            .batch,
        1
    );
    assert_eq!(
        store.event_provenance(admission.ingress()).unwrap(),
        Some(proof)
    );
    let undo = fresh(&mut store, OWNER, 16, 2);
    let db = fail_batches(&path);
    assert!(undo_event(&mut store, 1, &event(&undo), None, |_| Value::Unit.into()).is_err());
    absent(&store, &undo, 2);
    resume(db);
    assert_eq!(
        undo_event(&mut store, 1, &event(&undo), None, |_| Value::Unit.into())
            .unwrap()
            .batch,
        2
    );
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    for (verb, key) in [(6, 1), (16, 2)] {
        assert!(matches!(
            admit(&mut store, OWNER, verb, key),
            Admission::Redelivery { .. }
        ));
        assert!(
            store
                .space_receipt(OWNER, target(verb), &[key])
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn home_space_records_and_both_revocation_scopes_follow_the_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.sqlite");
    let mut store = Store::open(&path).unwrap();
    let key = SigningKey::from_seed(&[1; 32]);
    let issuer = PrincipalId(key.did().digest());
    let delegate = SigningKey::from_seed(&[2; 32]);
    store
        .initialize_space(Genesis {
            space_id: issuer.0,
            first_owner: issuer,
            created_at_ms: 0,
            root_lineage: None,
        })
        .unwrap();
    let mut copy = Store::open_in_memory().unwrap();
    copy.initialize_space(store.space_genesis().unwrap().unwrap())
        .unwrap();
    let issue = || {
        Delegation::issue(
            &key,
            delegate.did().clone(),
            Some(SigningKey::from_seed(&[91; 32]).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            0,
            Some(999),
        )
        .unwrap()
    };
    let link = issue();
    let unlisted = issue();
    for (n, action) in [
        None,
        Some(Target::Id(link.id)),
        Some(Target::Delegate(delegate.did().clone())),
    ]
    .into_iter()
    .enumerate()
    {
        let statement =
            action.map(|target| Revocation::sign(&key, key.did().clone(), target).unwrap());
        let admission = fresh(&mut store, issuer, if n == 0 { 80 } else { 81 }, n as u8);
        let mut call = event(&admission);
        call.space = issuer.0;
        let apply = |tx: &SpaceTransaction<'_, '_>| {
            match &statement {
                Some(record) => tx.revoke_delegation(record, &[])?,
                None => tx.record_delegation(&link)?,
            }
            Ok(Value::Unit.into())
        };
        let db = fail_batches(&path);
        assert!(submit(&mut store, &call, apply).is_err());
        absent(&store, &admission, n as u8);
        assert_eq!(
            store.delegations(issuer).unwrap().len() + store.revocations(issuer).unwrap().len(),
            n
        );
        resume(db);
        submit(&mut store, &call, apply).unwrap();
        store.park().unwrap();
        store = Store::open(&path).unwrap();
        store
            .read(|snapshot| {
                Sequencer::open(&mut copy, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    n as u64 + 1,
                    &mut |_, _, _| panic!("unexpected pattern event"),
                    BatchOptions::default(),
                )
            })
            .unwrap();
        assert!(copy.delegations(issuer).unwrap() == store.delegations(issuer).unwrap());
        assert!(copy.revocations(issuer).unwrap() == store.revocations(issuer).unwrap());
        assert!(store.delegations(issuer).unwrap() == [link.clone()]);
        assert!(store.delegation_recorded(issuer, link.id).unwrap());
        assert!(!store.delegation_recorded(issuer, unlisted.id).unwrap());
        assert!(!store.delegation_recorded(OWNER, link.id).unwrap());
        assert_eq!(store.revocations(issuer).unwrap().len(), n);
        assert_eq!(store.delegation_revoked(&link).unwrap(), n > 0);
        assert_eq!(store.delegation_revoked(&unlisted).unwrap(), n == 2);
    }

    // A chain with a revoked signer revokes nothing, and neither does one that
    // is too long.
    let statement = Revocation::sign(&key, key.did().clone(), Target::Id(unlisted.id)).unwrap();
    let admission = fresh(&mut store, issuer, 81, 3);
    let mut call = event(&admission);
    call.space = issuer.0;
    for (length, reason) in [
        (1, "Revoked signer"),
        (
            MAX_DELEGATION_CHAIN_LEN + 1,
            "Invalid revocation chain length",
        ),
    ] {
        let chain = vec![link.clone(); length];
        let refused = submit(&mut store, &call, |tx| {
            tx.revoke_delegation(&statement, &chain)?;
            Ok(Value::Unit.into())
        });
        assert!(format!("{:?}", refused.unwrap_err()).contains(reason));
    }
    absent(&store, &admission, 3);
    assert_eq!(store.revocations(issuer).unwrap().len(), 2);
}

#[test]
fn names_refusals_and_nonce_scope_use_the_same_memory_transactions() {
    let mut store = Store::open_in_memory().unwrap();
    owner(&mut store);
    let id = Id::from_bytes([2; 32]);
    let name = fresh(&mut store, OWNER, 90, 1);
    let proof = review(&mut store, &name, 31);
    let mut bad = event(&name);
    bad.review = Some(proof);
    bad.space = [0; 32];
    assert!(submit(&mut store, &bad, |_| panic!("Wrong space")).is_err());
    bad.space = SPACE;
    bad.now_ms = 101;
    assert!(submit(&mut store, &bad, |_| panic!("Expired nonce")).is_err());
    let wrong = fresh(&mut store, USER, 90, 2);
    let mut call = event(&wrong);
    call.review = Some(proof);
    assert!(submit(&mut store, &call, |_| panic!("Wrong principal")).is_err());
    let unname = fresh(&mut store, OWNER, 91, 3);
    let mut call = event(&unname);
    call.review = Some(proof);
    assert!(submit(&mut store, &call, |_| panic!("Wrong verb")).is_err());
    assert!(
        submit(&mut store, &event(&name), |tx| {
            tx.writer.bind_name(OWNER, Role::Owner, "demo", Some(id))?;
            Err(Error::Format("abort"))
        })
        .is_err()
    );
    absent(&store, &name, 1);
    submit(&mut store, &event(&name), |tx| {
        assert_eq!(
            tx.writer.bind_name(OWNER, Role::Owner, "demo", Some(id))?,
            names::Change::Applied
        );
        Ok(Value::Unit.into())
    })
    .unwrap();
    submit(&mut store, &event(&unname), |tx| {
        assert_eq!(
            tx.writer.release_name(OWNER, Role::Owner, "demo")?,
            names::Change::Applied
        );
        Ok(Value::Unit.into())
    })
    .unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit_space(
        &event(&wrong),
        EventOverlay::new(EventOutcome::Refused(RefusalReason::from(
            ReasonClass::Role(Role::Writer),
        ))),
        BatchOptions::default(),
        |_| panic!("Refusal ran"),
    )
    .unwrap();
    assert!(matches!(
        store
            .space_receipt(USER, target(90), &[2])
            .unwrap()
            .unwrap()
            .disposition,
        Disposition::Refused { .. }
    ));
}

#[test]
fn genesis_is_atomic_and_retry_does_not_reinstate_an_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let genesis = Genesis {
        space_id: SPACE,
        first_owner: OWNER,
        created_at_ms: 25,
        root_lineage: Some([4; 32]),
    };
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE INSERT ON members BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    assert!(store.initialize_space(genesis).is_err());
    assert_eq!(store.space_genesis().unwrap(), None);
    assert!(store.member_changes().unwrap().is_empty());
    resume(db);
    store.initialize_space(genesis).unwrap();
    assert_eq!(store.member_changes().unwrap()[0].cause, Cause::Genesis);
    store
        .set_member(Subject::Principal(USER), Some(Role::Owner))
        .unwrap();
    store.set_member(Subject::Principal(OWNER), None).unwrap();
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.space_genesis().unwrap(), Some(genesis));
    store.initialize_space(genesis).unwrap();
    assert_eq!(store.members().me(OWNER), None);
    assert!(
        store
            .initialize_space(Genesis {
                first_owner: USER,
                ..genesis
            })
            .is_err()
    );
    let admission = fresh(&mut store, USER, 3, 1);
    let mut wrong = event(&admission);
    wrong.space = [0; 32];
    assert!(submit(&mut store, &wrong, |_| panic!("Cross-space event ran")).is_err());
    absent(&store, &admission, 1);
}

#[test]
fn ordinary_batches_keep_provenance_on_the_delegated_event_only() {
    use commonfabric_core_store::sequencer::{OverlayView, QueuedEvent};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let proof = Provenance {
        delegate: USER,
        delegation_ids: vec![[7; 16], [1; 16]],
    };
    let mut ids = vec![];
    for rollback in [true, false] {
        let first = fresh(&mut store, OWNER, 33, 1);
        let second = fresh(&mut store, OWNER, 33, 2);
        let ingress = second.ingress();
        ids.push((first.ingress(), ingress));
        let db = rollback.then(|| fail_batches(&path));
        let report = Sequencer::open(&mut store, BatchLimits::default())
            .unwrap()
            .submit(
                vec![
                    first.queue([8; 32], vec![], None, 100, [0; 32]),
                    second.queue([8; 32], vec![], None, 100, [0; 32]),
                ],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
                },
                BatchOptions {
                    write_plane: Some(Box::new(|writer, _| {
                        writer.record_provenance(ingress, &proof)
                    })),
                    ..Default::default()
                },
            );
        if let Some(db) = db {
            assert!(report.is_err());
            assert_eq!(store.event_provenance(ingress).unwrap(), None);
            resume(db);
        } else {
            assert_eq!(report.unwrap().accepted, 2);
        }
    }
    store.park().unwrap();
    let store = Store::open(&path).unwrap();
    for ingress in [ids[0].0, ids[0].1, ids[1].0] {
        assert_eq!(store.event_provenance(ingress).unwrap(), None);
    }
    assert_eq!(store.event_provenance(ids[1].1).unwrap(), Some(proof));
}

#[path = "space_transactions/follow.rs"]
mod follow;

#[test]
fn admin_changes_preserve_multiple_changes_in_batch_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    owner(&mut store);
    store
        .write(|writer| {
            writer.record_admin(1, OWNER, AdminChange::Discard(5))?;
            writer.record_admin(1, OWNER, AdminChange::Discard(4))
        })
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.admin_changes(0).unwrap(),
        [
            (1, OWNER, AdminChange::Discard(5)),
            (1, OWNER, AdminChange::Discard(4)),
        ]
    );
    assert!(store.admin_changes(1).unwrap().is_empty());
}

#[test]
fn committed_space_verbs_replay_mutations_receipts_and_signatures() -> Result<()> {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("space.sqlite");
    let mut source = Store::open(&path)?;
    owner(&mut source);
    let mut copy = Store::open_in_memory()?;
    owner(&mut copy);
    let grant = fresh(&mut source, OWNER, 1, 1);
    let mut call = event(&grant);
    call.review = Some(review(&mut source, &grant, 42));
    review(&mut copy, &grant, 42);
    submit(&mut source, &call, |tx| {
        tx.set_member(permit(SpaceVerb::Grant(
            Subject::Principal(USER),
            Role::Writer,
        )))?;
        Ok(Value::Unit.into())
    })?;
    let name = fresh(&mut source, OWNER, 90, 2);
    let proof = Provenance {
        delegate: USER,
        delegation_ids: vec![[1; 16]],
    };
    let mut call = event(&name);
    call.provenance = Some(&proof);
    submit(&mut source, &call, |tx| {
        assert_eq!(
            tx.writer
                .bind_name(OWNER, Role::Owner, "item", Some(Id::from_bytes([3; 32])))?,
            names::Change::Applied
        );
        Ok(Value::Unit.into())
    })?;
    let replay = |dest: &mut Store, batch| {
        source.read(|snapshot| {
            Sequencer::open(dest, BatchLimits::default())?.replay_batch(
                snapshot,
                0,
                batch,
                &mut |_, _, _| panic!("space verb ran a compiled plan"),
                BatchOptions::default(),
            )
        })
    };
    for batch in 1..=2 {
        let report = replay(&mut copy, batch)?;
        let original = source.read(|s| read_batch(s, 0, batch))?.unwrap();
        let restored = copy.read(|s| read_batch(s, 0, batch))?.unwrap();
        assert_eq!(original, restored);
        assert_eq!(
            report.durable.space_position,
            original.header.space_position
        );
        let id = original.events[0].signer_id.unwrap();
        assert_eq!(
            copy.read(|s| commonfabric_core_store::signers::by_id(s, id))?,
            Some([6; 1952])
        );
        assert_eq!(
            restored.events[0].signature,
            commonfabric_core_store::log::LoggedSignature::new(
                &[8; commonfabric_core_identity::SIGNATURE_LEN]
            )
        );
    }
    assert_eq!(copy.review_nonce([42; 32], 100)?, None);
    assert_eq!(copy.members().me(USER), source.members().me(USER));
    assert_eq!(copy.member_changes()?[1], source.member_changes()?[1]);
    assert_eq!(
        copy.read(|s| s.names(Role::Owner))?,
        source.read(|s| s.names(Role::Owner))?
    );
    assert_eq!(copy.event_provenance(name.ingress())?, Some(proof));
    assert_eq!(
        copy.space_receipt(OWNER, target(90), &[2])?,
        source.space_receipt(OWNER, target(90), &[2])?
    );
    let original = source.read(|s| read_batch(s, 0, 1))?.unwrap();
    // A record that an earlier build wrote holds the signature alone. It
    // reads as the bytes it was written as, so a space that holds one still
    // opens, and it holds no signature that verifies now.
    let current = original.encode()?;
    let wrapped = [
        &[
            0xc5, 0x0c, 0xf9, 0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0xf6, 0x59, 0x0c,
            0xed,
        ][..],
        &[8; commonfabric_core_identity::SIGNATURE_LEN],
    ]
    .concat();
    let at = current
        .windows(wrapped.len())
        .position(|window| window == wrapped)
        .unwrap();
    let earlier = [
        &current[..at],
        &[0xc5, 0x0c, 0xed],
        &[8; commonfabric_core_identity::SIGNATURE_LEN],
        &current[at + wrapped.len()..],
    ]
    .concat();
    let read = commonfabric_core_store::log::BatchRecord::decode(&earlier)?;
    assert_eq!(read.events[0].signature.as_ref().unwrap().signature(), None);
    assert_eq!(read.encode()?, earlier);
    let db = Connection::open(&path)?;
    for (index, mut broken) in [original.clone(), original].into_iter().enumerate() {
        let event = &mut broken.events[0];
        if index == 0 {
            event.plan_hash = [9; 32];
        } else {
            event.signature = commonfabric_core_store::log::LoggedSignature::new(
                &[9; commonfabric_core_identity::SIGNATURE_LEN],
            );
        }
        db.execute(
            "UPDATE batch_log SET record=? WHERE batch=1",
            [broken.encode()?],
        )?;
        let mut dest = Store::open_in_memory()?;
        owner(&mut dest);
        assert!(replay(&mut dest, 1).is_err());
        assert!(dest.members().me(USER).is_none());
    }
    Ok(())
}
