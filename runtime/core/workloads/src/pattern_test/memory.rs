//! Installs test instances through the store without a filesystem journal.
//! The batch evidence follows the create and bind records of the reserved
//! space instance so a retained run has the same canonical log.

use super::*;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_store::{
    binding::{self, SourceInstall},
    events::{
        Admission, AdmissionConfig, AdmittedEvent, EventTarget, IngressReservations, PrincipalId,
        ReadAdmission,
    },
    instances::{Instance, mint_instance},
    log::{EventOutcome, LoggedArgument},
    schema::{Value, key::Kind, packed::Layout},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};

fn admit(
    store: &mut Store,
    actor: PrincipalId,
    event: Option<&[u8]>,
) -> binding::Result<AdmittedEvent> {
    let config = AdmissionConfig {
        block_size: 1.try_into().unwrap(),
        ..Default::default()
    };
    let block =
        IngressReservations::open(store, config.block_size, 0, |_| Ok(()))?.take_block(store)?;
    let target = EventTarget {
        instance: content_hash(space::SPACE_INSTANCE.as_bytes()),
        handler: if event.is_some() {
            space::SpaceVerbId::Instantiate as u32
        } else {
            0
        },
        owning_row: None,
    };
    let mut queue = ReadAdmission::open(store, config, block)?;
    match queue.admit(actor, target, event.map(<[u8]>::to_vec), START, START)? {
        Some(Admission::New(entry)) => Ok(entry),
        _ => Err(binding::Error::Format("Test setup admission failed")),
    }
}

pub(super) fn save(
    store: &mut Store,
    actor: PrincipalId,
    plans: &[SourcePlan],
    files: &SourceFiles,
) -> binding::Result<()> {
    let source = files.record("commonfabric-core-compiler")?;
    let install = SourceInstall::new(admit(store, actor, None)?, START, plans, &source, files)?;
    Sequencer::open(store, Default::default())?.save_source(install, None)?;
    Ok(())
}

fn commit(
    store: &mut Store,
    entry: AdmittedEvent,
    change: Vec<u8>,
    arguments: Vec<LoggedArgument>,
    result: Vec<u8>,
    write: impl FnOnce(&binding::Writer) -> binding::Result<()>,
) -> binding::Result<()> {
    let mut seq = Sequencer::open(store, Default::default())?;
    let mut evidence = vec![5];
    evidence.extend(entry.principal().0);
    evidence.extend((seq.durable().batch + 1).to_le_bytes());
    evidence.extend(entry.ingress().to_le_bytes());
    evidence.extend(change);
    let mut input = entry.queue([0; 32], arguments, Some(evidence), START, [0; 32]);
    if input.retry_key.is_none() {
        input.target = b"CF/admin/1".to_vec();
    }
    seq.submit(
        vec![input],
        &mut |_: &QueuedEvent, _: &mut OverlayView| {
            Ok(EventOverlay::new(EventOutcome::Accepted(result.clone())))
        },
        BatchOptions {
            coarse_time_ms: START,
            write_plane: Some(Box::new(move |writer, _| write(writer))),
            ..Default::default()
        },
    )?;
    Ok(())
}

pub(super) fn instantiate(
    store: &mut Store,
    actor: PrincipalId,
    plan: &ExecutablePlan,
    bindings: &Map<InputId, Binding>,
    event: &[u8],
    position: u64,
) -> binding::Result<Id> {
    let entry = admit(store, actor, Some(event))?;
    let id = mint_instance(
        &store.space_identity()?,
        entry.ingress(),
        SiteId(content_hash(b"CF/admin/instance")),
        0,
    );
    let row = Instance {
        id,
        lineage: plan.header.lineage,
        plan: executable_hash(plan)?,
        owner: None,
    };
    let mut change = vec![7];
    change.extend(id.as_bytes());
    change.extend(row.lineage.0);
    change.push(0);
    change.extend(content_hash(event));
    change.extend(position.to_le_bytes());
    commit(
        store,
        entry,
        change,
        vec![],
        id.as_bytes().to_vec(),
        |writer| writer.create_instance(row, bindings),
    )?;
    for (&input, binding) in bindings {
        let Source::Value(prior) = &binding.source else {
            return Err(binding::Error::Format("Expected constant test input"));
        };
        let record = Value::Record([(input.0, prior.value.clone())].into());
        let argument = LoggedArgument {
            value: Layout::new(1, [(0, Kind::Compound)].into())
                .encode(&[(0, record)].into(), |_| None)
                .map_err(|_| binding::Error::Format("Invalid test input"))?,
            label: prior.label,
        };
        let entry = admit(store, actor, None)?;
        let mut change = vec![3];
        change.extend(id.as_bytes());
        change.extend(input.0.to_le_bytes());
        commit(store, entry, change, vec![argument], vec![], |writer| {
            writer.rebind(id, input, binding)
        })?;
    }
    Ok(id)
}
