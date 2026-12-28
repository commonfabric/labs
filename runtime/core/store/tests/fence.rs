//! Store-level XSPACE-33..36 and T-XSPACE-9 with file-backed sequencers.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Barrier, Mutex},
    thread,
};

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{
    ExecutablePlan, Header, LineageId, ProfileHash, RelationDef, RelationId, RelationSource,
    RowKind, Scope, TypeDef, TypeId,
};
use commonfabric_core_kernel::Atom;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::PrincipalId,
    fence::{
        AuthorityConsumer, AuthorityDids, AuthorityResponder, FenceConfirmation, FenceCoordinator,
        FenceDependency, FenceError, FenceRefusal, ReadMode, SpendReceipt, SpendRequest,
        SpendResult, Submission, commit_with_spent_authority, fenced_commit, revocation_writer,
    },
    fence_mldsa65,
    labels::{ConsumedClaim, Grant, LabelStore},
    log::{BatchRecord, EventOutcome, PlaneRecord, RemoteBasisEntry, read_batch},
    members::{Role, Subject},
    schema::{Index, RelationKey},
    sequencer::{
        BatchHandler, BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer,
    },
};

fence_mldsa65!(Identity);
type Coordinator = FenceCoordinator<Identity>;
type Responder = AuthorityResponder<Identity>;
type Consumer = AuthorityConsumer<Identity>;
type Id = [u8; 32];
const A: Id = [1; 32];
const B: Id = [2; 32];
const GRANT: Id = [3; 32];
const CLAIM: ConsumedClaim = ConsumedClaim {
    class: 0,
    id: [4; 32],
};
const NOW: u64 = 10_000;
const REL: RelationKey = RelationKey {
    lineage: LineageId([5; 32]),
    relation: RelationId(1),
};

fn event(ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: [6; 32],
        target: b"write".to_vec(),
        retry_key: None,
        plan_hash: [7; 32],
        arguments: Vec::new(),
        evidence: None,
        admitted_at_ms: NOW as i64,
        random_seed: [8; 32],
        provenance: None,
    }
}

fn open(store: &mut Store) -> Sequencer<'_> {
    Sequencer::open(store, Default::default()).unwrap()
}

fn accepted(_: &QueuedEvent, _: &mut OverlayView<'_>) -> binding::Result<EventOverlay> {
    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
}

fn submission(handler: &mut dyn BatchHandler) -> Submission<'_> {
    Submission {
        events: vec![event(1)],
        handler,
        options: BatchOptions::default(),
    }
}

fn submit(store: &mut Store, overlay: EventOverlay, options: BatchOptions<'_>) -> u64 {
    let mut seq = open(store);
    let mut overlay = Some(overlay);
    let report = seq
        .submit(
            vec![event(seq.durable().batch + 1)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            options,
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    report.durable.batch
}

fn record(store: &Store, batch: u64) -> Option<BatchRecord> {
    store
        .reader()
        .unwrap()
        .read(|s| read_batch(s, 0, batch))
        .unwrap()
}

fn basis(space_id: Id, position: u64) -> RemoteBasisEntry {
    RemoteBasisEntry {
        space_id,
        generation: 0,
        position,
    }
}

fn dids(key: &SigningKey) -> AuthorityDids {
    AuthorityDids::from([(A, key.did().as_str().to_owned())])
}

fn dependency(space_id: Id) -> FenceDependency {
    FenceDependency {
        space_id,
        expected_generation: 0,
        relied_position: 0,
        required_grants: vec![GRANT],
        required_members: vec![],
        relied_rows: vec![],
    }
}

fn grant(store: &mut Store, deadline: Option<u64>) {
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| {
            tx.record_grant(Grant {
                id: GRANT,
                kind: "read".into(),
                resource: [9; 32],
                grantee: Atom::User("reader".into()),
                deadline: deadline.map(commonfabric_core_store::TimestampSecs),
            })
        })
        .unwrap();
}

fn revoke(store: &mut Store) -> u64 {
    let labels = LabelStore::open(store).unwrap();
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.plane_records.push(PlaneRecord::Revocation {
        grant: GRANT,
        record: GRANT.to_vec(),
    });
    submit(
        store,
        overlay,
        BatchOptions {
            write_plane: Some(revocation_writer(&labels)),
            ..Default::default()
        },
    )
}

fn confirm(
    store: &Store,
    key: &SigningKey,
    dep: &FenceDependency,
) -> Result<FenceConfirmation, FenceRefusal> {
    Responder::confirm(store, dep.space_id, key, dep, NOW, 100)
}

fn commit(
    local: &mut Sequencer<'_>,
    deps: &[FenceDependency],
    proofs: &[FenceConfirmation],
    keys: &AuthorityDids,
    now: u64,
) -> Result<BatchReport, FenceError> {
    fenced_commit::<Identity>(
        local,
        deps,
        proofs,
        keys,
        &|| now,
        submission(&mut accepted),
    )
}

#[test]
fn revocation_before_confirmation_refuses_the_batch_without_local_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut remote = Store::open(dir.path().join("remote")).unwrap();
    let mut store = Store::open(dir.path().join("local")).unwrap();
    let mut local = open(&mut store);
    let key = SigningKey::from_seed(&A);
    grant(&mut remote, None);
    let deps = [dependency(A)];
    let position = revoke(&mut remote);
    local.store().take_work();
    assert!(matches!(confirm(&remote, &key, &deps[0]),
        Err(FenceRefusal::Changed { at_position }) if at_position == position));
    assert!(matches!(
        commit(&mut local, &deps, &[], &dids(&key), NOW),
        Err(FenceError::MissingConfirmation)
    ));
    assert_eq!(local.store().take_work().rows_written, 0);
    assert_eq!(local.durable().batch, 0);
    assert!(record(local.store(), 1).is_none());
}

#[test]
fn later_revocation_preserves_the_confirmed_basis_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local");
    let mut remote = Store::open(dir.path().join("remote")).unwrap();
    let key = SigningKey::from_seed(&A);
    grant(&mut remote, None);
    submit(
        &mut remote,
        EventOverlay::new(EventOutcome::Accepted(vec![])),
        Default::default(),
    );
    let deps = [dependency(A)];
    let proof = confirm(&remote, &key, &deps[0]).unwrap();
    let position = proof.confirmed_position;
    let revoked = revoke(&mut remote);
    assert!(matches!(
        confirm(&remote, &key, &deps[0]),
        Err(FenceRefusal::Changed { .. })
    ));
    let mut store = Store::open(&path).unwrap();
    let report = commit(
        &mut open(&mut store),
        &deps,
        &[proof],
        &dids(&key),
        NOW + 99,
    )
    .unwrap();
    assert_eq!(report.accepted, 1);
    drop(store);
    let reopened = Store::open(path).unwrap();
    let batch = record(&reopened, 1).unwrap();
    assert_eq!(batch.remote_basis, [basis(A, position)]);
    assert_eq!(position, 1);
    assert!(batch.remote_basis[0].position < revoked);
}

#[test]
fn expiry_requires_a_new_confirmation_that_observes_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let mut remote = Store::open(dir.path().join("remote")).unwrap();
    let mut store = Store::open(dir.path().join("local")).unwrap();
    let mut local = open(&mut store);
    let key = SigningKey::from_seed(&A);
    grant(&mut remote, Some(11));
    let deps = [dependency(A)];
    for ttl in [0, u64::MAX] {
        assert!(matches!(
            Responder::confirm(&remote, A, &key, &deps[0], NOW, ttl),
            Err(FenceRefusal::InvalidWindow)
        ));
    }
    let proof = Responder::confirm(&remote, A, &key, &deps[0], NOW, 5000).unwrap();
    assert_eq!(proof.valid_until_ms, 11_000);
    assert!(matches!(
        Responder::confirm(&remote, A, &key, &deps[0], 11_000, 1),
        Err(FenceRefusal::Changed { .. })
    ));
    let proofs = [confirm(&remote, &key, &deps[0]).unwrap()];
    revoke(&mut remote);
    for now in [NOW + 100, NOW + 101] {
        assert!(matches!(
            commit(&mut local, &deps, &proofs, &dids(&key), now),
            Err(FenceError::Expired)
        ));
        assert!(matches!(
            Responder::confirm(&remote, A, &key, &deps[0], now, 100),
            Err(FenceRefusal::Changed { .. })
        ));
    }
    assert_eq!(local.durable().batch, 0);
}

#[test]
fn expiry_during_execution_rolls_back_the_whole_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut remote = Store::open(dir.path().join("remote")).unwrap();
    let mut store = Store::open(dir.path().join("local")).unwrap();
    let key = SigningKey::from_seed(&A);
    grant(&mut remote, None);
    let deps = [dependency(A)];
    let proofs = [confirm(&remote, &key, &deps[0]).unwrap()];
    install(&mut store);
    let now = Cell::new(NOW);
    let mut handler = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        now.set(NOW + 100);
        Ok(upsert(A))
    };
    assert!(matches!(
        fenced_commit::<Identity>(
            &mut open(&mut store),
            &deps,
            &proofs,
            &dids(&key),
            &|| now.get(),
            submission(&mut handler)
        ),
        Err(FenceError::Expired)
    ));
    assert!(record(&store, 1).is_none());
    assert!(
        store
            .reader()
            .unwrap()
            .read(|s| s.get(REL, &A))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        commit(
            &mut open(&mut store),
            &deps,
            &[Responder::confirm(&remote, A, &key, &deps[0], now.get(), 100).unwrap()],
            &dids(&key),
            now.get()
        )
        .unwrap()
        .accepted,
        1
    );
}

#[test]
fn rejects_forgery_rebinding_and_incomplete_coverage_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let mut remote = Store::open(dir.path().join("remote")).unwrap();
    let mut store = Store::open(dir.path().join("local")).unwrap();
    let mut local = open(&mut store);
    let key = SigningKey::from_seed(&A);
    let keys = dids(&key);
    grant(&mut remote, None);
    let deps = [dependency(A)];
    let proof = confirm(&remote, &key, &deps[0]).unwrap();
    local.store().take_work();
    for mutate in [
        |p: &mut FenceConfirmation| p.signature[0] ^= 1,
        |p: &mut FenceConfirmation| p.signature.clear(),
        |p: &mut FenceConfirmation| p.valid_until_ms += 1,
        |p: &mut FenceConfirmation| p.confirmed_position += 1,
        |p: &mut FenceConfirmation| p.space_position += 1,
        |p: &mut FenceConfirmation| p.generation += 1,
        |p: &mut FenceConfirmation| p.request_digest[0] ^= 1,
    ] {
        let mut altered = proof.clone();
        mutate(&mut altered);
        assert!(matches!(
            commit(&mut local, &deps, &[altered], &keys, NOW),
            Err(FenceError::InvalidSignature)
        ));
    }
    let proofs = [proof];
    assert!(matches!(
        commit(
            &mut local,
            &deps,
            &proofs,
            &dids(&SigningKey::from_seed(&B)),
            NOW
        ),
        Err(FenceError::InvalidSignature)
    ));
    assert!(matches!(
        commit(&mut local, &deps, &proofs, &AuthorityDids::new(), NOW),
        Err(FenceError::UnknownAuthority)
    ));
    let mut altered = deps.clone();
    altered[0].required_grants.push(B);
    assert!(matches!(
        commit(&mut local, &altered, &proofs, &keys, NOW),
        Err(FenceError::RequestMismatch)
    ));
    altered[0].expected_generation = 1;
    assert!(matches!(
        confirm(&remote, &key, &altered[0]),
        Err(FenceRefusal::GenerationChanged)
    ));
    assert!(matches!(
        commit(&mut local, &altered, &proofs, &keys, NOW),
        Err(FenceError::GenerationChanged)
    ));
    altered[0].expected_generation = 0;
    altered[0].relied_position = 1;
    assert!(matches!(
        confirm(&remote, &key, &altered[0]),
        Err(FenceRefusal::PositionBehind)
    ));
    assert!(matches!(
        commit(&mut local, &altered, &proofs, &keys, NOW),
        Err(FenceError::PositionBehind)
    ));
    assert!(matches!(
        Responder::confirm(&remote, B, &key, &deps[0], NOW, 1),
        Err(FenceRefusal::WrongSpace)
    ));
    assert_eq!(local.store().take_work().rows_written, 0);
    assert_eq!(local.durable().batch, 0);
}

#[test]
fn display_skips_dispatch_and_a_commit_requests_all_authorities_in_parallel() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("local")).unwrap();
    let mut local = open(&mut store);
    let deps = [dependency(B), dependency(A)];
    let keys = [A, B]
        .map(|id| (id, SigningKey::from_seed(&id).did().as_str().to_owned()))
        .into();
    assert!(
        Coordinator::request(ReadMode::Display, &deps, |_| panic!(
            "display dispatched a fence"
        ))
        .unwrap()
        .is_empty()
    );
    let barrier = Barrier::new(2);
    let proofs = Coordinator::request(ReadMode::FencedCommit, &deps, |dep| {
        let id = dep.space_id;
        let mut remote = Store::open(dir.path().join(id[0].to_string())).unwrap();
        grant(&mut remote, None);
        barrier.wait();
        Responder::confirm(
            &remote,
            id,
            &SigningKey::from_seed(&id),
            dep,
            NOW,
            u64::from(id[0]) * 100,
        )
    })
    .unwrap();
    let refused = Coordinator::request(ReadMode::FencedCommit, &deps, |dep| {
        let id = dep.space_id;
        let mut remote = Store::open(dir.path().join(id[0].to_string())).unwrap();
        if id == A {
            revoke(&mut remote);
        }
        confirm(&remote, &SigningKey::from_seed(&id), dep)
    });
    assert!(matches!(
        refused,
        Err(FenceError::Refused(FenceRefusal::Changed { .. }))
    ));
    assert!(matches!(
        commit(
            &mut local,
            &[deps[0].clone(), deps[0].clone()],
            &proofs,
            &keys,
            NOW
        ),
        Err(FenceError::DuplicateSpace)
    ));
    assert!(matches!(
        commit(&mut local, &deps, &proofs[..1], &keys, NOW),
        Err(FenceError::MissingConfirmation)
    ));
    assert!(matches!(
        commit(
            &mut local,
            &deps,
            &[proofs[0].clone(), proofs[0].clone()],
            &keys,
            NOW
        ),
        Err(FenceError::UnexpectedConfirmation)
    ));
    assert!(matches!(
        commit(&mut local, &deps, &proofs, &keys, NOW + 100),
        Err(FenceError::Expired)
    ));
    assert_eq!(local.durable().batch, 0);
    assert_eq!(
        commit(&mut local, &deps, &proofs, &keys, NOW + 99)
            .unwrap()
            .accepted,
        1
    );
    assert_eq!(
        record(local.store(), 1).unwrap().remote_basis,
        [basis(A, 0), basis(B, 0)]
    );
}

#[test]
fn member_demotion_or_removal_before_confirmation_refuses_the_fence() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("remote")).unwrap();
    let key = SigningKey::from_seed(&A);
    grant(&mut store, None);
    store
        .set_member(Subject::Principal(PrincipalId(A)), Some(Role::Owner))
        .unwrap();
    let member = Subject::Principal(PrincipalId(B));
    store.set_member(member, Some(Role::Writer)).unwrap();
    let mut dep = dependency(A);
    dep.required_members.push((PrincipalId(B), Role::Writer));
    confirm(&store, &key, &dep).unwrap();
    for role in [Some(Role::Reader), None] {
        store.set_member(member, role).unwrap();
        assert!(matches!(
            confirm(&store, &key, &dep),
            Err(FenceRefusal::Changed { .. })
        ));
    }
}

fn install(store: &mut Store) {
    let relation = RelationDef {
        row_type: TypeId(0),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: BTreeMap::new(),
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    };
    store
        .install_plan(&ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: REL.lineage,
            },
            types: vec![TypeDef::Row {
                fields: BTreeMap::new(),
            }],
            relations: BTreeMap::from([(REL.relation, relation)]),
            inputs: BTreeMap::new(),
            queries: BTreeMap::new(),
            views: BTreeMap::new(),
            constants: vec![],
            functions: Vec::new(),
            handlers: BTreeMap::new(),
            rules: BTreeMap::new(),
            effects: BTreeMap::new(),
            templates: BTreeMap::new(),
            sub_plans: BTreeMap::new(),
            policies: BTreeMap::new(),
            labels: BTreeMap::new(),
            interface: Default::default(),
        })
        .unwrap();
}

fn upsert(id: Id) -> EventOverlay {
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.upserts.push((
        REL,
        Row {
            id,
            partition: 0,
            owner: A,
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: BTreeMap::new(),
            field_labels: BTreeMap::new(),
            reference_labels: BTreeMap::new(),
            visibility: BTreeMap::from([(Index::Owner, 0)]),
        },
    ));
    overlay
}

#[test]
fn confirms_an_unchanged_row_past_unrelated_batches_but_refuses_an_edit_or_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("remote")).unwrap();
    let key = SigningKey::from_seed(&A);
    install(&mut store);
    grant(&mut store, None);
    submit(&mut store, upsert(A), Default::default());
    submit(
        &mut store,
        EventOverlay::new(EventOutcome::Accepted(vec![])),
        Default::default(),
    );
    let mut dep = dependency(A);
    dep.relied_rows.push((REL, A, 1));
    dep.relied_position = 2;
    assert!(matches!(
        confirm(&store, &key, &dep),
        Err(FenceRefusal::PositionBehind)
    ));
    dep.relied_position = 1;
    submit(&mut store, upsert(B), Default::default());
    let proof = confirm(&store, &key, &dep).unwrap();
    assert_eq!((proof.confirmed_position, proof.space_position), (3, 2));
    submit(&mut store, upsert(A), Default::default());
    assert!(matches!(
        confirm(&store, &key, &dep),
        Err(FenceRefusal::Changed { .. })
    ));
    dep.relied_position = 3;
    dep.relied_rows[0].2 = 3;
    confirm(&store, &key, &dep).unwrap();
    let mut deletion = EventOverlay::new(EventOutcome::Accepted(vec![]));
    deletion.deletes.push((REL, A));
    submit(&mut store, deletion, Default::default());
    assert!(matches!(
        confirm(&store, &key, &dep),
        Err(FenceRefusal::Changed { .. })
    ));
}

fn request(request_id: Id) -> SpendRequest {
    SpendRequest {
        space_id: A,
        generation: 0,
        claim: CLAIM,
        request_id,
    }
}

fn spend(
    authority: &mut Store,
    key: &SigningKey,
    req: &SpendRequest,
) -> Result<SpendResult, FenceError> {
    let mut seq = open(authority);
    let next = seq.durable().batch + 1;
    Consumer::spend_claim(&mut seq, A, key, req, event(next), NOW)
}

#[test]
fn retries_return_the_identical_signed_outcome_after_restart_without_another_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("authority");
    let key = SigningKey::from_seed(&A);
    let mut authority = Store::open(&path).unwrap();
    let first = spend(&mut authority, &key, &request(A)).unwrap();
    let SpendResult::Committed(receipt) = &first else {
        panic!("claim was fresh")
    };
    assert_eq!(
        receipt
            .verify::<Identity>(&request(A), key.did().as_str())
            .unwrap(),
        basis(A, 1)
    );
    let batch = record(&authority, 1).unwrap();
    assert_eq!(
        batch.plane_records,
        [PlaneRecord::ConsumedClaim { claim: CLAIM.id }]
    );
    assert!(batch.events[0].outcome.applied());
    drop(authority);
    let mut authority = Store::open(path).unwrap();
    assert_eq!(spend(&mut authority, &key, &request(A)).unwrap(), first);
    assert_eq!(
        spend(&mut authority, &key, &request(B)).unwrap(),
        SpendResult::AlreadySpent
    );
    let mut other = request(A);
    other.claim.id = B;
    assert!(matches!(
        spend(&mut authority, &key, &other),
        Err(FenceError::RequestMismatch)
    ));
    assert!(
        !LabelStore::open(&authority)
            .unwrap()
            .is_consumed(&other.claim)
    );
    assert_eq!(open(&mut authority).durable().batch, 1);
}

#[test]
fn failure_of_the_authority_log_insert_rolls_back_the_claim_and_retry_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("authority");
    let key = SigningKey::from_seed(&A);
    let mut authority = Store::open(&path).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON batch_log BEGIN SELECT RAISE(ABORT,'fault'); END",
        )
        .unwrap();
    assert!(matches!(
        spend(&mut authority, &key, &request(A)),
        Err(FenceError::Store(_))
    ));
    assert!(record(&authority, 1).is_none());
    assert!(!LabelStore::open(&authority).unwrap().is_consumed(&CLAIM));
    connection.execute_batch("DROP TRIGGER fail").unwrap();
    assert!(matches!(
        spend(&mut authority, &key, &request(B)).unwrap(),
        SpendResult::Committed(_)
    ));
}

#[test]
fn local_rollback_leaves_remote_authority_spent_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("authority");
    let key = SigningKey::from_seed(&A);
    let mut authority = Store::open(&path).unwrap();
    let mut local = Store::open(dir.path().join("local")).unwrap();
    let mut handler = accepted;
    let mut input = submission(&mut handler);
    input.options.write_plane = Some(Box::new(|_, _| {
        Err(binding::Error::Format("Injected local fault"))
    }));
    let result = commit_with_spent_authority::<Identity>(
        &mut open(&mut local),
        A,
        0,
        CLAIM,
        &dids(&key),
        |req| spend(&mut authority, &key, req),
        input,
    );
    assert!(matches!(
        result,
        Err(FenceError::Store(binding::Error::Format(
            "Injected local fault"
        )))
    ));
    assert!(record(&local, 1).is_none());
    drop(authority);
    let mut authority = Store::open(path).unwrap();
    assert!(LabelStore::open(&authority).unwrap().is_consumed(&CLAIM));
    assert_eq!(
        spend(&mut authority, &key, &request(B)).unwrap(),
        SpendResult::AlreadySpent
    );
}

#[test]
fn invalid_spend_receipts_never_reach_the_local_handler() {
    let dir = tempfile::tempdir().unwrap();
    let mut authority = Store::open(dir.path().join("authority")).unwrap();
    let mut local = Store::open(dir.path().join("local")).unwrap();
    let key = SigningKey::from_seed(&A);
    for mutate in [
        |p: &mut SpendReceipt| p.signature[0] ^= 1,
        |p: &mut SpendReceipt| p.position += 1,
        |p: &mut SpendReceipt| p.claim.class += 1,
        |p: &mut SpendReceipt| p.request_id = A,
        |p: &mut SpendReceipt| p.generation += 1,
        |p: &mut SpendReceipt| p.space_id = B,
    ] {
        let result = commit_with_spent_authority::<Identity>(
            &mut open(&mut local),
            A,
            0,
            CLAIM,
            &dids(&key),
            |req| {
                let SpendResult::Committed(mut receipt) = spend(&mut authority, &key, req)? else {
                    panic!("expected retry")
                };
                mutate(&mut receipt);
                Ok(SpendResult::Committed(receipt))
            },
            submission(&mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                panic!("unverified receipt reached handler")
            }),
        );
        assert!(matches!(
            result,
            Err(FenceError::InvalidSignature | FenceError::RequestMismatch)
        ));
    }
    assert!(record(&local, 1).is_none());
}

fn race(order: Option<[usize; 2]>) -> [bool; 2] {
    let dir = tempfile::tempdir().unwrap();
    let authority = Mutex::new(Store::open(dir.path().join("authority")).unwrap());
    let key = SigningKey::from_seed(&A);
    let barrier = Barrier::new(2);
    let run = |index: usize| {
        let mut local = Store::open(dir.path().join(index.to_string())).unwrap();
        let result = commit_with_spent_authority::<Identity>(
            &mut open(&mut local),
            A,
            0,
            CLAIM,
            &dids(&key),
            |req| {
                if order.is_none() {
                    barrier.wait();
                }
                spend(&mut authority.lock().unwrap(), &key, req)
            },
            submission(&mut accepted),
        );
        match result {
            Ok(report) => {
                assert_eq!(report.accepted, 1);
                assert_eq!(record(&local, 1).unwrap().remote_basis, [basis(A, 1)]);
                true
            }
            Err(FenceError::AlreadySpent) => {
                assert!(record(&local, 1).is_none());
                false
            }
            other => panic!("unexpected spend outcome {other:?}"),
        }
    };
    let winners = if let Some([first, second]) = order {
        let mut won = [false; 2];
        won[first] = run(first);
        won[second] = run(second);
        won
    } else {
        thread::scope(|scope| {
            let first = scope.spawn(|| run(0));
            let second = scope.spawn(|| run(1));
            [first.join().unwrap(), second.join().unwrap()]
        })
    };
    let mut authority = authority.into_inner().unwrap();
    assert_eq!(open(&mut authority).durable().batch, 1);
    assert!(LabelStore::open(&authority).unwrap().is_consumed(&CLAIM));
    winners
}

#[test]
fn exactly_the_first_consumer_commits_in_either_order() {
    assert_eq!(race(Some([0, 1])), [true, false]);
    assert_eq!(race(Some([1, 0])), [false, true]);
}

#[test]
fn concurrent_consumers_have_one_winner_at_the_single_writer() {
    let [first, second] = race(None);
    assert_ne!(first, second);
}

#[test]
fn request_digest_binds_each_guard_and_is_independent_of_list_order() {
    let mut dep = dependency(A);
    dep.required_grants.push(B);
    dep.required_members = vec![
        (PrincipalId(A), Role::Reader),
        (PrincipalId(B), Role::Owner),
    ];
    dep.relied_rows = vec![(REL, A, 1), (REL, B, 2)];
    let digest = dep.request_digest();
    dep.required_grants.reverse();
    dep.required_members.reverse();
    dep.relied_rows.reverse();
    assert_eq!(dep.request_digest(), digest);
    for mutate in [
        |d: &mut FenceDependency| d.space_id = B,
        |d: &mut FenceDependency| d.expected_generation += 1,
        |d: &mut FenceDependency| d.relied_position += 1,
        |d: &mut FenceDependency| d.required_grants.clear(),
        |d: &mut FenceDependency| d.required_members[0].1 = Role::Reader,
        |d: &mut FenceDependency| d.required_members[0].0 = PrincipalId(A),
        |d: &mut FenceDependency| d.relied_rows[0].0.lineage = LineageId(B),
        |d: &mut FenceDependency| d.relied_rows[0].0.relation = RelationId(2),
        |d: &mut FenceDependency| d.relied_rows[0].1 = A,
        |d: &mut FenceDependency| d.relied_rows[0].2 += 1,
    ] {
        let mut changed = dep.clone();
        mutate(&mut changed);
        assert_ne!(changed.request_digest(), digest);
    }
}

#[test]
fn local_guard_refusal_discards_the_row_but_keeps_the_remote_spend() {
    let dir = tempfile::tempdir().unwrap();
    let mut authority = Store::open(dir.path().join("authority")).unwrap();
    let mut local = Store::open(dir.path().join("local")).unwrap();
    install(&mut local);
    let key = SigningKey::from_seed(&A);
    let report = commit_with_spent_authority::<Identity>(
        &mut open(&mut local),
        A,
        0,
        CLAIM,
        &dids(&key),
        |req| spend(&mut authority, &key, req),
        submission(&mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = upsert(A);
            overlay.version_guards.push((REL, A, Some(1)));
            Ok(overlay)
        }),
    )
    .unwrap();
    assert_eq!((report.accepted, report.refused), (0, 1));
    assert!(
        local
            .reader()
            .unwrap()
            .read(|s| s.get(REL, &A))
            .unwrap()
            .is_none()
    );
    assert!(LabelStore::open(&authority).unwrap().is_consumed(&CLAIM));
    assert_eq!(
        spend(&mut authority, &key, &request(B)).unwrap(),
        SpendResult::AlreadySpent
    );
}

#[test]
fn lost_spend_reply_allows_only_the_original_local_invocation_to_retry() {
    let dir = tempfile::tempdir().unwrap();
    let mut authority = Store::open(dir.path().join("authority")).unwrap();
    let mut local = Store::open(dir.path().join("local")).unwrap();
    let key = SigningKey::from_seed(&A);
    let mut attempt = |target: &[u8], lose_reply: bool| {
        let mut handler = accepted;
        let mut input = submission(&mut handler);
        input.events[0].target = target.to_vec();
        commit_with_spent_authority::<Identity>(
            &mut open(&mut local),
            A,
            0,
            CLAIM,
            &dids(&key),
            |req| {
                let outcome = spend(&mut authority, &key, req)?;
                if lose_reply {
                    Err(FenceError::DispatchFailed)
                } else {
                    Ok(outcome)
                }
            },
            input,
        )
    };
    assert!(matches!(
        attempt(b"first", true),
        Err(FenceError::DispatchFailed)
    ));
    assert!(matches!(
        attempt(b"other", false),
        Err(FenceError::AlreadySpent)
    ));
    assert_eq!(attempt(b"first", false).unwrap().accepted, 1);
    assert_eq!(open(&mut authority).durable().batch, 1);
    assert_eq!(open(&mut local).durable().batch, 1);
}

#[test]
fn row_and_grant_fences_stop_at_the_exact_expiry_millisecond() {
    for timed_row in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("remote")).unwrap();
        let key = SigningKey::from_seed(&A);
        install(&mut store);
        grant(&mut store, (!timed_row).then_some(200));
        let mut overlay = upsert(A);
        overlay.upserts[0].1.expiry =
            timed_row.then_some(commonfabric_core_store::TimestampSecs(200));
        submit(&mut store, overlay, Default::default());
        let mut dep = dependency(A);
        dep.relied_rows.push((REL, A, 1));
        dep.relied_position = 1;
        assert_eq!(
            Responder::confirm(&store, A, &key, &dep, 199_999, 100)
                .unwrap()
                .valid_until_ms,
            200_000
        );
        assert!(matches!(
            Responder::confirm(&store, A, &key, &dep, 200_000, 100),
            Err(FenceRefusal::Changed { .. })
        ));
    }
}
