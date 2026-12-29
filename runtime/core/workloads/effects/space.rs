//! A single writer with one installed model destination and real label classes.

use std::{collections::BTreeMap, path::Path};

use commonfabric_core_exec::outbox::{OutboxCheck, SinkSpec};
use commonfabric_core_ir::plan::ExecutablePlan;
use commonfabric_core_kernel::{Atom, IntegrityAtom, Label};
use commonfabric_core_server::{auth::did, connectors::OutboxDispatcher};
use commonfabric_core_store::{
    binding::Store,
    events::{AdmissionConfig, EventAdmission, EventTarget, PrincipalId},
    labels::LabelStore,
    members::{Role, Subject},
    outbox::Outbox,
    sequencer::QueuedEvent,
};

pub type Id = [u8; 32];
pub const USER: PrincipalId = PrincipalId([4; 32]);
pub const INSTANCE: Id = [5; 32];
pub const SINK: Id = [6; 32];
pub const LIMIT: usize = 256 * 1024;
pub const TEAM: u32 = 1;
pub const PRIVATE: u32 = 2;
pub const AUTHOR: u32 = 3;
pub const MODEL: u32 = 4;

/// The person who asks may read this class.
pub fn team() -> Atom {
    Atom::User(did(&USER.0))
}
/// The person who asks may not read this class.
pub fn private() -> Atom {
    Atom::Service("private".into())
}

pub fn model() -> Label {
    Label {
        confidentiality: vec![vec![team()]],
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "model".into(),
            enforcer: None,
        }],
    }
}

pub fn sinks() -> BTreeMap<Id, SinkSpec> {
    [(
        SINK,
        SinkSpec {
            sink_id: SINK,
            integrity: model().integrity,
            repeatable: true,
            idempotent: true,
            max_retries: 1,
            max_requests: 64,
            max_response_bytes: LIMIT,
            recipient: commonfabric_core_kernel::Recipient::Service,
        },
    )]
    .into()
}

pub fn check(sinks: &BTreeMap<Id, SinkSpec>) -> OutboxCheck<'_> {
    OutboxCheck { sinks }
}

pub fn install(path: &Path, plan: &ExecutablePlan) -> Store {
    let mut store = Store::open(path).unwrap();
    store.install_plan(plan).unwrap();
    store
        .set_member(Subject::Principal(USER), Some(Role::Owner))
        .unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            let user = did(&USER.0);
            for (class, label) in [
                (
                    TEAM,
                    Label {
                        confidentiality: vec![vec![team()]],
                        ..Default::default()
                    },
                ),
                (
                    PRIVATE,
                    Label {
                        confidentiality: vec![vec![private()]],
                        ..Default::default()
                    },
                ),
                (
                    AUTHOR,
                    Label {
                        confidentiality: vec![vec![team()]],
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: user,
                            message_id: None,
                        }],
                    },
                ),
                (MODEL, model()),
            ] {
                assert_eq!(tx.intern_class(label)?, class);
            }
            Ok(())
        })
        .unwrap();
    store
}

pub fn open(store: Store) -> Outbox {
    Outbox::open(EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap())
        .unwrap()
}

pub fn dispatcher(outbox: Outbox) -> OutboxDispatcher {
    OutboxDispatcher::open(outbox.into_store(), sinks()).unwrap()
}

pub fn event(
    plan_hash: Id,
    ingress: u64,
    handler: u32,
    owning_row: Option<Id>,
    now: i64,
) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: USER.0,
        plan_hash,
        target: EventTarget {
            instance: INSTANCE,
            handler,
            owning_row,
        }
        .encode(),
        retry_key: None,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: now,
        random_seed: [0; 32],
        provenance: None,
    }
}

pub fn response(out: &Outbox, id: Id, plan: Id, now: i64) -> QueuedEvent {
    let request = out.request(id).unwrap().unwrap();
    let reply = out.response(id).unwrap().unwrap();
    event(
        plan,
        reply.ingress,
        request.binding.handler,
        request.binding.owning_row,
        now,
    )
}
