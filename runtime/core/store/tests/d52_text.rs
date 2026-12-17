//! T-CLIENT-32 durable insertion order across individual commits and reopens.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use commonfabric_core_ir::{
    collaborative::{Change, Edit},
    plan::{
        ExecutablePlan, FieldDef, FieldId, FieldType, Header, LineageId, ProfileHash, RelationDef,
        RelationId, RelationSource, RowKind, Scope, StorageClass, TypeDef, TypeId, executable_hash,
    },
};
use commonfabric_core_kernel::text::{Anchor, Coalescer, Side, Slice, Span};
use commonfabric_core_store::{
    binding::{Row, RowLabels, Store},
    log::{EventOutcome, read_batch},
    schema::{Index, RelationKey, Value},
    sequencer::{
        BatchLimits, EventOverlay, OverlayView, QueuedEvent, Sequencer,
        text::{self, Field},
    },
};
use std::collections::BTreeMap;

const RELATION: RelationKey = RelationKey {
    lineage: LineageId([42; 32]),
    relation: RelationId(29),
};
const FIELD: Field = Field {
    relation: RELATION,
    row: [1; 32],
    field: 4,
};

fn plan() -> ExecutablePlan {
    let ty = FieldType {
        ty: TypeId(0),
        optional: true,
        requires_integrity: None,
    };
    let relation = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: BTreeMap::from([(
            FieldId(4),
            FieldDef {
                ty: ty.clone(),
                nested_path: None,
                storage: StorageClass::CollaborativeText,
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
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: RELATION.lineage,
        },
        types: vec![
            TypeDef::String,
            TypeDef::Row {
                fields: BTreeMap::from([(FieldId(4), ty)]),
            },
        ],
        relations: BTreeMap::from([(RELATION.relation, relation)]),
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

fn row() -> Row {
    Row {
        id: FIELD.row,
        partition: 0,
        owner: [3; 32],
        issuer: None,
        labels: RowLabels {
            declared: 9,
            derived: 5,
            integrity: 1,
            existence: 2,
            link: 3,
        },
        expiry: None,
        version: -1,
        occurrence: None,
        fields: BTreeMap::from([(4, Value::Text(b"ab".to_vec()))]),
        field_labels: BTreeMap::from([(4, 8)]),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, 2)]),
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn insertion(s: &str, anchor: Option<Anchor>) -> Vec<Span> {
    let mut c = Coalescer::default();
    c.splice(1, 0..0, &utf16(s), anchor).unwrap();
    c.spans()
}

fn run(order: &[u8], parent: Vec<Span>, coord: u32, independent: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text");
    let schema = plan();
    let hash = executable_hash(&schema).unwrap().0;
    let event = |n: u8, ingress: u64| QueuedEvent {
        ingress,
        principal: [n; 32],
        target: vec![9; 36],
        retry_key: Some(vec![7; 16]),
        plan_hash: hash,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 100,
        random_seed: [4; 32],
    };
    let mut token = None;
    for (index, n) in std::iter::once(0).chain(order.iter().copied()).enumerate() {
        let mut store = Store::open(&path).unwrap();
        if n == 0 {
            store.install_plan(&schema).unwrap()
        }
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        let result = seq
            .submit(
                vec![event(n, index as u64 + 1)],
                &mut |input: &QueuedEvent, view: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    let t = view.provisional_token(&event(1, 2))?;
                    if n == 0 {
                        token = Some(t);
                        overlay.upserts.push((RELATION, row()));
                    } else if n == 6 {
                        view.edit_text(
                            &mut overlay,
                            FIELD,
                            None,
                            vec![Change {
                                from: 1,
                                to: 2,
                                insert: vec![],
                            }],
                        )?
                        .unwrap();
                    } else if n == 4 || n == 5 {
                        view.edit_text(
                            &mut overlay,
                            FIELD,
                            Some(0),
                            vec![Change {
                                from: if n == 4 { 1 } else { 0 },
                                to: if n == 4 { 1 } else { 0 },
                                insert: utf16(if n == 4 { "MW" } else { "Z" }),
                            }],
                        )?
                        .unwrap();
                    } else {
                        assert_eq!(token, Some(t));
                        let anchor = |coord| {
                            Some(Anchor {
                                span_token: t,
                                coord,
                                side: Side::After,
                            })
                        };
                        let action = match n {
                            1 => parent.clone(),
                            2 => insertion("Y", anchor(coord)),
                            3 if independent => insertion("MW", None),
                            3 => insertion("W", anchor(0)),
                            _ => unreachable!(),
                        };
                        let version = view
                            .edit_burst(&mut overlay, FIELD, 0, input, action)?
                            .unwrap();
                        assert_eq!(version, index as u64);
                        if n == 2 && !independent && order.len() == 3 {
                            view.anchor_text(
                                &mut overlay,
                                FIELD,
                                None,
                                text::Anchor {
                                    holder: FIELD,
                                    slot: 0,
                                    offset: 1,
                                    right: true,
                                    writer_label: 8,
                                    field_label: 8,
                                },
                            )?
                            .unwrap();
                        }
                    }
                    Ok(overlay)
                },
                Default::default(),
            )
            .unwrap();
        assert_eq!(result.physical_row_writes, 1);
    }
    let store = Store::open(path).unwrap();
    if independent && order.iter().all(|&n| n <= 3) {
        let mut copy = Store::open(dir.path().join("replay")).unwrap();
        copy.install_plan(&schema).unwrap();
        let mut replay = Sequencer::open(&mut copy, BatchLimits::default()).unwrap();
        store
            .reader()
            .unwrap()
            .read(|s| {
                for batch in 1..=order.len() as u64 + 1 {
                    let log = read_batch(s, 0, batch)?.unwrap();
                    replay.replay_batch(
                        s,
                        0,
                        batch,
                        &mut |_, _, view| {
                            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                            if batch == 1 {
                                overlay.upserts.push((RELATION, row()))
                            } else {
                                view.replay_burst(&mut overlay, FIELD, &log.plane_records[0])?
                                    .unwrap();
                            }
                            Ok(overlay)
                        },
                        Default::default(),
                    )?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(
            copy.read(|s| s.get(RELATION, &FIELD.row)).unwrap(),
            store.read(|s| s.get(RELATION, &FIELD.row)).unwrap()
        );
    }
    store
        .read(|s| {
            let ops = text::since(s, FIELD, 0)?.unwrap();
            assert_eq!(ops.len(), order.len());
            let mut units = utf16("ab");
            let mut ties = 0;
            for op in &ops {
                units = op.edit.apply(&units).unwrap();
                let Some(record) = op.provisional.as_ref() else {
                    continue;
                };
                ties += record.ties.len();
                for tie in &record.ties {
                    assert_eq!(tie.anchor_burst_id, vec![7; 16]);
                    if parent.len() == 2 {
                        assert_eq!((tie.span_ordinal, tie.sub_offset), (1, 1));
                    }
                }
            }
            assert_eq!(ties, if independent { 1 } else { order.len() - 1 });
            if !independent && order.len() == 3 {
                let last = ops.last().unwrap();
                assert_eq!(last.provisional.as_ref().unwrap().relocations.len(), 2);
                assert_eq!(text::anchors(s, FIELD)?[0].offset, 4);
                let pending = Edit::new(
                    4,
                    vec![Change {
                        from: 1,
                        to: 2,
                        insert: utf16("y"),
                    }],
                )
                .unwrap();
                assert_eq!(
                    last.map(&pending).unwrap().apply(&units).unwrap(),
                    utf16("aXWZyTb")
                );
            }
            let result = String::from_utf16(&units).unwrap();
            assert_eq!(
                s.get(RELATION, &FIELD.row)?.unwrap().fields[&4],
                Value::Text(result.as_bytes().to_vec())
            );
            Ok(result)
        })
        .unwrap()
}

#[test]
fn all_six_orders_keep_connected_groups_contiguous() {
    for order in [
        [1, 2, 3],
        [1, 3, 2],
        [2, 1, 3],
        [2, 3, 1],
        [3, 1, 2],
        [3, 2, 1],
    ] {
        assert_eq!(
            run(&order, insertion("XZ", None), 0, true),
            if order[0] == 3 { "aMWXYZb" } else { "aXYZMWb" }
        );
    }
}

#[test]
fn late_parent_relocates_orphans_and_their_positions() {
    assert_eq!(run(&[2, 3, 1], insertion("XZT", None), 1, false), "aXWZYTb");
}

#[test]
fn anchors_survive_prefix_interior_and_earlier_site_deletions() {
    for order in [[1, 2], [2, 1]] {
        let mut c = Coalescer::default();
        c.splice(1, 0..0, &utf16("PXZ"), None).unwrap();
        let before = c.spans()[0]
            .deltas([1; 16])
            .next()
            .unwrap()
            .anchor(0, Side::After)
            .unwrap();
        c.splice(1, 0..1, &[], None).unwrap();
        let after = c.spans()[0]
            .deltas([1; 16])
            .next()
            .unwrap()
            .anchor(0, Side::After)
            .unwrap();
        assert_eq!(run(&order, c.spans(), before.coord, false), "aYXZb");
        assert_eq!(run(&order, c.spans(), after.coord, false), "aXYZb");
        let mut c = Coalescer::default();
        c.splice(1, 0..0, &utf16("XPZQ"), None).unwrap();
        c.splice(1, 1..2, &[], None).unwrap();
        assert_eq!(run(&order, c.spans(), 2, false), "aXZYQb");
        let mut c = Coalescer::default();
        c.splice(0, 0..0, &utf16("P"), None).unwrap();
        c.splice(1, 0..0, &utf16("XZ"), None).unwrap();
        c.splice(0, 0..1, &[], None).unwrap();
        assert_eq!(
            c.spans()[0].slices,
            [Slice::Deleted {
                coord_start: 0,
                len: 1
            }]
        );
        assert_eq!(run(&order, c.spans(), 1, false), "aXYZb");
    }
}

#[test]
fn ordinary_edits_share_the_same_position_history() {
    assert_eq!(run(&[2, 6, 1], insertion("XZ", None), 0, true), "aXZb");
    assert_eq!(run(&[2, 4, 1], insertion("XZ", None), 0, true), "aXYZMWb");
    assert_eq!(run(&[2, 5, 1], insertion("XZ", None), 0, true), "ZaXYZb");
    assert_eq!(run(&[5, 1, 2], insertion("XZ", None), 0, true), "ZaXYZb");
}
