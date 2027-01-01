//! Installs test bundles and their initial state through the store. The batch evidence follows
//! the create and bind records of the reserved space instance.

use super::*;
use commonfabric_core_ir::identity::{Cause, Id, mint};
use commonfabric_core_store::{
    binding::{self, SourceInstall},
    events::{
        Admission, AdmissionConfig, AdmittedEvent, EventTarget, IngressReservations, PrincipalId,
        ReadAdmission,
    },
    instances::{Instance, Link, mint_instance},
    log::{EventOutcome, LoggedArgument},
    schema::{RelationKey, Value, key::Kind, packed::Layout},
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

type Seeds = Vec<(RelationKey, binding::Row)>;

impl Initial {
    // Mint each occurrence once, with the instance's creation ingress. A
    // required collection binds a handle, a defaulted list binds row references.
    fn bind(
        self,
        store: &mut Store,
        plan: &ExecutablePlan,
        instance: Id,
        ingress: u64,
    ) -> binding::Result<(Map<InputId, Binding>, Seeds)> {
        let Self {
            mut bindings,
            collections,
            public,
        } = self;
        let identity = store.space_identity()?;
        let mut seeds = Vec::new();
        if collections.is_empty() {
            return Ok((bindings, seeds));
        }
        let invalid = |error| match error {
            commonfabric_core_store::labels::Error::Binding(error) => error,
            _ => binding::Error::Format("Invalid collection index label"),
        };
        let mut classes = LabelStore::open(store).map_err(invalid)?;
        for (input, list) in collections {
            let Collection {
                relation,
                rows,
                existence,
                fields: labels,
            } = list;
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let owner = *instance.as_bytes();
            let collection = client::session_key(owner, relation, 0).id;
            let indexes = store.indexes(key)?;
            let mut references = Vec::new();
            for (ordinal, fields) in rows.into_iter().enumerate() {
                let ordinal = ordinal as u64;
                let id = mint(
                    &identity,
                    &Cause::Occurrence {
                        collection,
                        ingress,
                        ordinal,
                    },
                );
                references.push(Some(Value::Ref(*id.as_bytes())));
                let mut seed = binding::Row {
                    id: *id.as_bytes(),
                    owner,
                    partition: 0,
                    issuer: None,
                    expiry: None,
                    version: ingress as i64,
                    occurrence: Some(ordinal.to_be_bytes().to_vec()),
                    labels: binding::RowLabels {
                        declared: public,
                        derived: public,
                        existence,
                        link: public,
                        integrity: public,
                    },
                    field_labels: fields.keys().map(|id| (*id, labels[id])).collect(),
                    fields,
                    reference_labels: Map::new(),
                    visibility: Map::new(),
                };
                for &index in &indexes {
                    let shape = seed
                        .index_label(&plan.relations[&relation], index, |id| {
                            classes.class_shape(id)
                        })
                        .ok_or(binding::Error::Format("Missing collection index label"))?;
                    let class = match classes.find_class(&shape) {
                        Some(class) => class,
                        None => classes
                            .write(store, |tx| tx.intern_class_shape(&shape))
                            .map_err(invalid)?,
                    };
                    seed.visibility.insert(index, class);
                }
                seeds.push((key, seed));
            }
            let ty = plan.inputs[&input].ty;
            let row = plan.relations[&relation].row_type;
            let source = match plan.types[ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                } if row_type == row => Source::Reference(Link {
                    instance: owner,
                    relation: relation.0,
                    row: *collection.as_bytes(),
                    field: 0,
                    label: public,
                    supplier: public,
                    writable: false,
                }),
                TypeDef::Array { element }
                    if matches!(plan.types[element.0 as usize],
                    TypeDef::Reference { kind: RefKind::RowRef { row_type } } if row_type == row) =>
                {
                    Source::Value(Labeled {
                        value: Value::Array(references),
                        label: public,
                    })
                }
                _ => return Err(binding::Error::Format("Incompatible collection input")),
            };
            bindings.insert(
                input,
                Binding {
                    source,
                    fields: Map::new(),
                    allow_skip: false,
                },
            );
        }
        Ok((bindings, seeds))
    }
}

pub(super) fn instantiate(
    store: &mut Store,
    actor: PrincipalId,
    plan: &ExecutablePlan,
    initial: Initial,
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
    let public = initial.public;
    let (bindings, mut rows) = initial.bind(store, plan, id, entry.ingress())?;
    let row = Instance {
        id,
        lineage: plan.header.lineage,
        plan: executable_hash(plan)?,
        owner: None,
    };
    rows.extend(space::collection_defaults(
        store,
        row,
        plan,
        public,
        |input, _| bindings.contains_key(&input),
    )?);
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
        |writer| {
            writer.create_instance(row, &bindings)?;
            for (relation, seed) in rows {
                writer.upsert(relation, &seed)?;
            }
            Ok(())
        },
    )?;
    for (&input, binding) in &bindings {
        if matches!(binding.source, Source::Reference(_) | Source::Instance(_)) {
            continue;
        }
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
