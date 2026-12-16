//! Conditions under which a request cannot omit stored rows.

use super::*;
use crate::exec_core::{empty, fixture::*};
use commonfabric_core_kernel::{Atom, make_principal};
use commonfabric_core_store::{binding::Store, schema::Index};

fn lock() -> String {
    PlanLock::new("01".repeat(32)).unwrap().to_json().unwrap()
}

fn verb(plan: &ExecutablePlan) -> Option<Named> {
    handler(plan, HANDLER, Default::default())
}

#[test]
fn a_template_can_mount_other_views() {
    let mut plan = fixture();
    assert!(view(&plan, VIEW).is_none());
    plan.views.get_mut(&VIEW).unwrap().template = None;
    assert!(view(&plan, VIEW).is_some());
}

#[test]
fn a_session_field_needs_a_join_before_windowing() {
    let mut plan = fixture();
    assert!(local_fields(&plan, REL));
    plan.interface.field_scopes.insert(
        FieldUse {
            relation: REL,
            field: KEY,
        },
        Scope::PerSession,
    );
    assert!(!local_fields(&plan, REL));
}

#[test]
fn an_import_can_read_other_instances() {
    let mut plan = fixture();
    assert!(local(&plan, verb(&plan)).is_some());
    plan.interface.requires.insert(
        InterfaceId(0),
        MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        },
    );
    assert!(local(&plan, verb(&plan)).is_none());
}

#[test]
fn a_sent_event_can_read_other_relations() {
    let mut plan = fixture();
    plan.handlers
        .get_mut(&HANDLER)
        .unwrap()
        .effects
        .sends
        .insert(EventTarget::Handler { handler: HANDLER });
    assert!(verb(&plan).is_none());
}

#[test]
fn creating_an_instance_can_read_other_relations() {
    let mut plan = fixture();
    plan.handlers
        .get_mut(&HANDLER)
        .unwrap()
        .effects
        .creates_instances
        .insert(SubPlanUseId(0));
    assert!(verb(&plan).is_none());
}

#[test]
fn a_reviewed_writer_needs_the_mounted_template() {
    let mut plan = fixture();
    plan.interface.reviewed_writers.insert(HANDLER);
    assert!(verb(&plan).is_none());
}

#[test]
fn a_missing_effect_query_prevents_a_selective_load() {
    let mut plan = fixture();
    plan.handlers
        .get_mut(&HANDLER)
        .unwrap()
        .effects
        .reads
        .queries
        .insert(QueryId(1));
    assert!(verb(&plan).is_none());
}

#[test]
fn an_unresolved_row_reference_prevents_a_selective_load() {
    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = REF;
    assert!(verb(&plan).unwrap().relations.contains(&REL));
    plan.relations.clear();
    assert!(verb(&plan).is_none());
}

#[test]
fn a_missing_lock_cannot_identify_the_singletons() {
    assert!(scanned(&fixture(), None, Default::default()).is_none());
}

#[test]
fn an_invalid_lock_cannot_identify_the_singletons() {
    for bad in [&b"{}"[..], &[255]] {
        assert!(scanned(&fixture(), Some(bad), Default::default()).is_none());
    }
}

fn members(source: CollectionSource) {
    let mut plan = fixture();
    plan.views
        .get_mut(&VIEW)
        .unwrap()
        .inputs
        .insert(ViewInput::Members {
            collection: source,
            interface: InterfaceId(0),
        });
    assert!(scanned(&plan, Some(lock().as_bytes()), Default::default()).is_none());
}

#[test]
fn bound_members_can_reach_unlisted_rows() {
    members(CollectionSource::Binding { input: InputId(0) });
}

#[test]
fn members_in_a_field_can_reach_unlisted_rows() {
    members(CollectionSource::Field {
        field: FieldUse {
            relation: REL,
            field: KEY,
        },
    });
}

fn interface(source: CollectionSource) {
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().source = RelationSource::Interface {
        collection: source,
        interface: InterfaceId(0),
        fields: Default::default(),
    };
    assert!(scanned(&plan, Some(lock().as_bytes()), [REL].into()).is_none());
}

#[test]
fn a_bound_interface_has_no_local_source() {
    interface(CollectionSource::Binding { input: InputId(0) });
}

#[test]
fn an_interface_in_a_field_has_no_local_source() {
    interface(CollectionSource::Field {
        field: FieldUse {
            relation: REL,
            field: KEY,
        },
    });
}

#[test]
fn a_missing_interface_query_has_no_source_summary() {
    interface(CollectionSource::Query { query: QueryId(42) });
}

#[test]
fn a_borrowed_collection_always_loads_its_rows() {
    let plan = fixture();
    let load = loaded(&plan, Some(lock().as_bytes()), verb(&plan).unwrap()).unwrap();
    assert!(load.appends.contains(&REL));
    assert!(!load.scan(REL, false));
    assert!(load.scan(REL, true));
}

#[test]
fn an_argument_target_overrides_an_append() {
    let plan = fixture();
    let names = handler(&plan, HANDLER, [REL].into()).unwrap();
    let load = loaded(&plan, Some(lock().as_bytes()), names).unwrap();
    assert!(load.scan(REL, false));
    assert!(load.appends.is_empty());
}

fn window() -> SortedWindow {
    SortedWindow {
        relation: REL,
        index: Index::Declared(1),
        rows: 1,
    }
}

#[test]
fn a_second_use_of_a_window_relation_requires_all_rows() {
    let plan = fixture();
    let names = Named {
        relations: [REL].into(),
        window: Some(window()),
        appends: Default::default(),
    };
    let mut lock = PlanLock::new("01".repeat(32)).unwrap();
    lock.relations.active.insert("root/PerSpace".into(), REL.0);
    lock.fields.entry(REL.0).or_default();
    let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), names).unwrap();
    assert!(load.window.is_none());
    assert!(load.scanned.contains(&REL));
}

fn seek(number: f64, private: bool, skipped: u8) -> Option<Vec<Row>> {
    let mut plan = fixture();
    plan.types[INT.0 as usize] = TypeDef::Number;
    plan.relations.get_mut(&REL).unwrap().indexes.insert(
        SearchIndexId(1),
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field { field: KEY },
                direction: Direction::Ascending,
            }],
        },
    );
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&plan).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let class = labels
        .write(&mut store, |tx| {
            let public = tx.intern_class(Label::default())?;
            if private {
                tx.intern_class(Label {
                    confidentiality: vec![vec![Atom::User("other".into())]],
                    ..Default::default()
                })
            } else {
                Ok(public)
            }
        })
        .unwrap();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|write| {
            for i in 0..=skipped {
                let mut row = empty([i + 1; 32], [1; 32], 0, &indexes);
                row.fields
                    .insert(KEY.0, Value::Number(Number::new(number).bits()));
                row.visibility.insert(window().index, class);
                write.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let clearance = Clearance::new(&make_principal(42, &[]), &[], labels.position());
    store
        .read(|s| {
            window_rows(s, &labels, &clearance, key, &window(), 42, |r| {
                r.id[0] > skipped
            })
        })
        .unwrap()
}

#[test]
fn a_readable_window_skips_a_few_foreign_rows() {
    assert_eq!(seek(1.0, false, 2).unwrap()[0].id, [3; 32]);
}
#[test]
fn a_withheld_index_class_requires_a_scan() {
    assert!(seek(1.0, true, 0).is_none());
}
#[test]
fn a_nan_sort_key_requires_a_scan() {
    assert!(seek(f64::NAN, false, 0).is_none());
}
#[test]
fn too_many_foreign_rows_require_a_scan() {
    assert!(seek(1.0, false, 70).is_none());
}

#[test]
fn an_offline_execution_loads_the_complete_projection() {
    assert!(direct(None::<()>, Some(()), false, false).is_none());
}

#[test]
fn an_internal_event_has_no_peer_summary() {
    assert!(direct(Some(()), None::<()>, false, false).is_none());
}

#[test]
fn a_branch_needs_the_branch_projection() {
    assert!(direct(Some(()), Some(()), true, false).is_none());
}

#[test]
fn a_queue_request_reads_the_selected_request_row() {
    assert!(direct(Some(()), Some(()), false, true).is_none());
}

#[test]
fn a_mounted_interface_can_read_unlisted_rows() {
    assert!(!bounded(true, false, Some(false), || true));
}

#[test]
fn a_configured_root_can_read_unlisted_rows() {
    assert!(!bounded(false, true, Some(false), || true));
}

#[test]
fn a_grant_needs_the_second_row_check() {
    assert!(!bounded(false, false, Some(true), || true));
}

#[test]
fn a_projection_without_a_peer_cannot_skip_label_checks() {
    assert!(!bounded(false, false, None, || true));
}

#[test]
fn one_inadmissible_class_requires_all_rows() {
    assert!(!bounded(false, false, Some(false), || false));
}

#[test]
fn a_direct_local_verb_is_bounded() {
    assert!(
        direct(Some(()), Some(()), false, false).is_some()
            && bounded(false, false, Some(false), || true)
    );
}

#[test]
fn an_unresolved_class_requires_all_rows() {
    assert!(!admits_class(1, None, |_| true));
}

#[test]
fn an_exchange_needs_the_per_row_check() {
    use commonfabric_core_kernel::{ExchangeUnit, FactoredLabel};
    let unit = ExchangeUnit::new(vec![vec![Atom::User("reader".into())]], vec![], vec![]).unwrap();
    let label = FactoredLabel::new(Label::default(), vec![unit]).unwrap();
    assert!(!admits_class(1, Some(&label), |_| true));
}

#[test]
fn a_nonpublic_class_zero_requires_all_rows() {
    use commonfabric_core_kernel::FactoredLabel;
    let label = FactoredLabel::new(
        Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        },
        vec![],
    )
    .unwrap();
    assert!(admits_class(1, Some(&label), |_| true));
    assert!(!admits_class(0, Some(&label), |_| true));
}

#[test]
fn a_peer_who_cannot_admit_a_label_needs_the_complete_load() {
    assert!(!admits_class(1, Some(&Default::default()), |_| false));
}

#[test]
fn a_missing_view_has_no_relation_summary() {
    assert!(view(&fixture(), ViewId(42)).is_none());
}

#[test]
fn a_missing_handler_has_no_effect_summary() {
    assert!(handler(&fixture(), HandlerId(42), Default::default()).is_none());
}

#[test]
fn a_missing_relation_has_no_source_summary() {
    assert!(scanned(&fixture(), Some(lock().as_bytes()), [RelationId(42)].into()).is_none());
}

#[test]
fn a_missing_argument_type_has_no_known_reference_targets() {
    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = TypeId(1000);
    assert!(verb(&plan).is_none());
}
