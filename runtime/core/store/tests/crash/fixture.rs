//! Builds a space with one relation and events that write two partitions.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldDef, FieldId, FieldType, Header, LineageId, ProfileHash, RelationDef,
    RelationId, RelationSource, RowKind, Scope, StorageClass, TypeDef, TypeId,
};

use crate::{
    binding::{Result, Row, RowLabels},
    events::{Admission, EventTarget, PrincipalId},
    image::{FieldKind, OrderColumn, OrderKey, RelationColumnSpec},
    log::EventOutcome,
    park::{OpenSpace, ParkedSpace, SpaceLifecycle, WakeError},
    schema::{Index, RelationKey, Value},
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, RuleFiring},
};

pub(super) const RELATION: RelationKey = RelationKey {
    lineage: LineageId([7; 32]),
    relation: RelationId(1),
};
pub(super) const PRINCIPAL: PrincipalId = PrincipalId([1; 32]);
pub(super) const TARGET: EventTarget = EventTarget {
    instance: [2; 32],
    handler: 3,
    owning_row: None,
};

pub(super) fn lifecycle(path: &Path, reserve: u64) -> SpaceLifecycle<'static> {
    let mut space = ParkedSpace::new(path);
    space.admission.block_size = reserve.try_into().unwrap();
    SpaceLifecycle::new(space)
}

pub(super) fn wake<'a>(
    space: &'a mut SpaceLifecycle<'static>,
    path: &Path,
) -> std::result::Result<&'a mut OpenSpace<'static>, WakeError> {
    let (bound, journal) = restore_journal(path)?;
    space.open_space(bound, journal)
}

/// Exercises all writer startup steps, including the epoch sync, before admission.
pub(super) fn wake_writer<'a>(
    space: &'a mut SpaceLifecycle<'static>,
    path: &Path,
) -> std::result::Result<&'a mut OpenSpace<'static>, WakeError> {
    let (bound, journal) = restore_journal(path)?;
    space.open_writer(bound, journal)
}

fn restore_journal(path: &Path) -> Result<(u64, impl FnMut(u64) -> Result<()> + use<>)> {
    let path = path.with_extension("journal");
    let bound = match fs::read(&path) {
        Ok(bytes) => {
            let (entries, tail) = bytes.as_chunks::<8>();
            assert!(tail.is_empty());
            entries.last().copied().map_or(0, u64::from_le_bytes)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("{error}"),
    };
    Ok((bound, move |bound: u64| {
        let mut journal = OpenOptions::new().create(true).append(true).open(&path)?;
        journal.write_all(&bound.to_le_bytes())?;
        Ok(journal.sync_all()?)
    }))
}

pub(super) fn plan() -> ExecutablePlan {
    let field = FieldType {
        ty: TypeId(0),
        optional: true,
        requires_integrity: None,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: RELATION.lineage,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Row {
                fields: BTreeMap::from([(FieldId(1), field.clone())]),
            },
        ],
        relations: BTreeMap::from([(
            RELATION.relation,
            RelationDef {
                row_type: TypeId(1),
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: BTreeMap::from([(
                    FieldId(1),
                    FieldDef {
                        ty: field,
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )]),
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: BTreeMap::new(),
                source: RelationSource::Stored,
            },
        )]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

pub(super) fn columns() -> RelationColumnSpec {
    RelationColumnSpec {
        fields: BTreeMap::from([(1, FieldKind::Value(crate::schema::key::Kind::Int))]),
        indexes: BTreeMap::from([(
            Index::Owner,
            vec![OrderKey {
                column: OrderColumn::Owner,
                descending: false,
            }],
        )]),
    }
}

pub(super) fn id(number: u64) -> [u8; 32] {
    let mut id = [0; 32];
    id[24..].copy_from_slice(&number.to_be_bytes());
    id
}

pub(super) fn row(number: u64, partition: u32) -> Row {
    Row {
        id: id(number),
        partition,
        owner: PRINCIPAL.0,
        issuer: None,
        labels: RowLabels {
            declared: 0,
            derived: 0,
            integrity: 0,
            existence: 0,
            link: 0,
        },
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::from([(1, Value::Int(number.try_into().unwrap()))]),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, 0)]),
    }
}

pub(super) fn outcome() -> EventOutcome {
    EventOutcome::Accepted(b"result".to_vec())
}

pub(super) fn admit(open: &mut OpenSpace<'_>, key: &[u8]) -> QueuedEvent {
    let Admission::New(event) = open
        .admit(PRINCIPAL, TARGET, Some(key.to_vec()), 100, 100)
        .unwrap()
    else {
        panic!("Expected a newly admitted event");
    };
    event.queue([0; 32], Vec::new(), None, 100, [0; 32])
}

pub(super) fn submit(
    open: &mut OpenSpace<'_>,
    events: Vec<QueuedEvent>,
    pair: bool,
    firings: &[RuleFiring],
) -> Result<BatchReport> {
    open.submit(
        events,
        &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(outcome());
            overlay.upserts.push((RELATION, row(event.ingress * 2, 0)));
            if pair {
                overlay
                    .upserts
                    .push((RELATION, row(event.ingress * 2 + 1, 7)));
            }
            overlay.rule_firings.extend_from_slice(firings);
            Ok(overlay)
        },
        BatchOptions::default(),
    )
}
