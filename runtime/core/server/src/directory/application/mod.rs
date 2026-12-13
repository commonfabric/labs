//! Executes directory instances at the space writer's durable prefix. Only
//! checked projections and durable receipts cross the socket boundary.

mod event;
mod read;

use super::{Peer, create::Live};
use crate::queue::journal;
use crate::{
    HostResult,
    auth::did,
    exec_core::{ExecSpaceCore, Receipts},
    lifecycle::now,
    protocol::Positions,
};
use commonfabric_core_exec::{
    World,
    client::{self, BrowserPolicy, BrowserSession, ConfirmedRow},
};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::events::{AdmissionConfig, IngressReservations, ReadAdmission};
use commonfabric_core_store::{binding::Store, labels::LabelStore, schema::RelationKey};
pub(super) use read::Read;
use std::collections::BTreeMap;

pub(super) struct Worker {
    identity: SpaceIdentity,
    admission: ReadAdmission,
    public: u32,
    pub receipts: Receipts,
}

impl Worker {
    pub fn new(store: &mut Store) -> HostResult<Self> {
        // The directory owns the reader for the lifetime of the space.
        let core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
        let (_, handle) = Receipts::attach(store, &core)?;
        let receipts = handle
            .lock()
            .expect("receipt reader")
            .take()
            .ok_or("Missing receipt reader")?;
        let public =
            LabelStore::open(store)?.write(store, |tx| tx.intern_class(Default::default()))?;
        Ok(Self {
            identity: store.space_identity()?,
            receipts,
            admission: admission(store)?,
            public,
        })
    }
}

struct Projection {
    policy: BrowserPolicy,
    session: BrowserSession,
    world: World,
    labels: LabelDictionary,
    classes: LabelStore,
    positions: Positions,
}

// The short partition selects a user clock. Check the full principal and
// instance together for row ownership, including on partition collisions.
fn owner(instance: [u8; 32], principal: [u8; 32], scope: Scope) -> [u8; 32] {
    if scope == Scope::PerUser {
        commonfabric_core_ir::bundle::content_hash(&[instance, principal].concat())
    } else {
        instance
    }
}

impl Live {
    fn projection(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        plan: &ExecutablePlan,
    ) -> Option<Projection> {
        let principal = peer.session.principal.0;
        let partition = u32::from_le_bytes(principal[..4].try_into().ok()?).max(1);
        let mut reader = self.reader.borrow_mut();
        let (store, head, rows) = reader
            .read(|snapshot| {
                let mut rows = vec![];
                for (&relation, def) in &plan.relations {
                    if def.scope == Scope::PerSession {
                        continue;
                    }
                    let key = RelationKey {
                        lineage: plan.header.lineage,
                        relation,
                    };
                    for row in snapshot.scan_relation(key)? {
                        if row.owner == owner(instance, principal, def.scope)
                            && row.partition
                                == if def.scope == Scope::PerSpace {
                                    0
                                } else {
                                    partition
                                }
                        {
                            rows.push(ConfirmedRow {
                                relation,
                                row: row.into(),
                            });
                        }
                    }
                }
                Ok((
                    LabelStore::load(snapshot),
                    snapshot.image_positions()?,
                    rows,
                ))
            })
            .ok()?;
        let store = store.ok()?;
        let mut labels = LabelDictionary::new();
        labels.advance_positions(store.position()).ok()?;
        let mut classes = BTreeMap::new();
        for row in &rows {
            let row = &row.row;
            for &id in row
                .field_labels
                .values()
                .chain([&row.labels.existence, &row.labels.derived])
            {
                if let std::collections::btree_map::Entry::Vacant(slot) = classes.entry(id) {
                    let shape = store.dictionary().resolve(store.label(id)?).ok()?;
                    if !shape.exchange_units().is_empty() {
                        return None;
                    }
                    let label = commonfabric_core_kernel::Label {
                        confidentiality: shape.confidentiality().to_vec(),
                        integrity: shape.integrity().to_vec(),
                    };
                    if id == 0 && label != Default::default() || !peer.verified.admits_label(&label)
                    {
                        return None;
                    }
                    slot.insert(labels.intern(label).ok()?);
                }
            }
        }
        let policy = BrowserPolicy {
            instance,
            partition,
            time: now() / 1000,
            position: store.position(),
            ..Default::default()
        };
        let world = client::materialize(&policy, plan, rows, &mut labels, &classes).ok()?;
        Some(Projection {
            policy,
            world,
            labels,
            classes: store,
            session: BrowserSession {
                principal: did(&principal),
                id: peer.id.to_vec(),
            },
            positions: Positions {
                space: head.space_position,
                user: Some(*head.partitions.get(&partition).unwrap_or(&0)),
            },
        })
    }
}

fn admission(store: &mut Store) -> HostResult<ReadAdmission> {
    // Administration and application turns share the durable ingress bound.
    let config = AdmissionConfig {
        block_size: 1.try_into()?,
        ..Default::default()
    };
    let (bound, append) = journal(store)?;
    let block =
        IngressReservations::open(store, config.block_size, bound, append)?.take_block(store)?;
    Ok(ReadAdmission::open(store, config, block)?)
}
