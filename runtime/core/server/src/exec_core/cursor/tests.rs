//! Conditions under which a request cannot omit stored rows.

use super::*;
use crate::exec_core::{empty, fixture::*};
use commonfabric_core_kernel::{Atom, ReadLimit, make_principal};
use commonfabric_core_store::binding::RowScope;
use commonfabric_core_store::{
    binding::{Reader, Store},
    log::EventOutcome,
    schema::Index,
    sequencer::{EventOverlay, OverlayView, QueuedEvent, Sequencer},
};

fn lock() -> String {
    PlanLock::new("01".repeat(32)).unwrap().to_json().unwrap()
}

fn verb(plan: &ExecutablePlan) -> Option<Named> {
    handler(plan, HANDLER, Default::default(), false)
}

#[test]
fn a_local_template_has_a_bounded_read_set() {
    let mut plan = fixture();
    assert!(view(&plan, VIEW, &[], None, &Default::default()).is_some());
    plan.views.get_mut(&VIEW).unwrap().template = None;
    assert!(view(&plan, VIEW, &[], None, &Default::default()).is_some());
}

#[test]
fn a_dynamic_member_cannot_supply_a_static_read_set() {
    let mut plan = fixture();
    plan.templates.get_mut(&TemplateId(0)).unwrap().root = TemplateNode::MemberView {
        member: HoleId(0),
        interface: InterfaceId(0),
        view: VIEW,
    };
    assert!(view(&plan, VIEW, &[], None, &Default::default()).is_none());
    plan.interface.reviewed_writers.insert(HANDLER);
    assert!(verb(&plan).is_none());
}

#[test]
fn child_session_columns_leave_wish_bindings_alone() {
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerSession;
    let mut lock = PlanLock::new("01".repeat(32)).unwrap();
    lock.relations
        .active
        .insert("child/PerSession".into(), REL.0);
    lock.fields
        .entry(REL.0)
        .or_default()
        .active
        .insert("count".into(), KEY.0);
    let input = InputId(17);
    lock.exports
        .active
        .insert("input:child.count".into(), input.0);
    plan.inputs.insert(
        input,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source: WishSource::Home,
                name: "count".into(),
            }),
        },
    );
    let mut inputs = BTreeMap::new();
    session_inputs(&plan, &lock, &mut inputs).unwrap();
    assert!(!inputs.contains_key(&input));
    let binding = FieldUse {
        relation: REL,
        field: KEY,
    };
    inputs.insert(input, binding.clone());
    session_inputs(&plan, &lock, &mut inputs).unwrap();
    assert_eq!(inputs[&input], binding);
    plan.inputs.get_mut(&input).unwrap().wish = None;
    inputs.clear();
    session_inputs(&plan, &lock, &mut inputs).unwrap();
    assert_eq!(inputs[&input], binding);
}

#[test]
fn a_session_field_needs_a_join_before_windowing() {
    let mut plan = fixture();
    assert!(local_fields(&plan, REL));
    assert!(session_independent(&plan));
    plan.interface.field_scopes.insert(
        FieldUse {
            relation: REL,
            field: KEY,
        },
        Scope::PerSession,
    );
    assert!(!local_fields(&plan, REL));
    assert!(!session_independent(&plan));
}

fn importing_plan() -> ExecutablePlan {
    let mut plan = fixture();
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
    plan
}

#[test]
fn an_import_preserves_the_consumers_declared_read_set() {
    assert_eq!(
        verb(&importing_plan()).unwrap().relations,
        verb(&fixture()).unwrap().relations
    );
}

/// A plan whose rows refer to an instance.
fn referring_plan() -> ExecutablePlan {
    let mut plan = importing_plan();
    let value = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Instance {
            interface: InterfaceId(0),
        },
    });
    let optional = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value });
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .ty
        .ty = optional;
    plan
}

#[test]
fn only_unconfigured_imports_need_to_scan_for_stored_handles() {
    let read = |plan: &ExecutablePlan, configured: bool| {
        loaded(
            plan,
            Some(lock().as_bytes()),
            Named::rows(Default::default()),
            configured.then_some(&[][..]),
        )
        .unwrap()
        .scanned
    };
    assert!(!read(&importing_plan(), false).contains(&REL));
    let plan = referring_plan();
    assert!(read(&plan, false).contains(&REL));
    assert!(!read(&plan, true).contains(&REL));
}

#[test]
fn a_handler_needs_rows_with_instances_only_for_its_argument() {
    let plan = referring_plan();
    let scans = |names| {
        let load = loaded(&plan, Some(lock().as_bytes()), names, None).unwrap();
        load.scan(REL, false)
    };
    let event = |unresolved| handler(&plan, HANDLER, Default::default(), unresolved).unwrap();
    assert!(!scans(event(false)));
    assert!(scans(event(true)));
    assert!(scans(Named::rows(Default::default())));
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
fn calling_an_instance_reads_no_other_relation() {
    let mut plan = fixture();
    let before = verb(&plan).unwrap().relations;
    let sends = &mut plan.handlers.get_mut(&HANDLER).unwrap().effects.sends;
    sends.insert(EventTarget::Member {
        interface: InterfaceId(0),
        verb: VerbId(0),
    });
    assert_eq!(verb(&plan).unwrap().relations, before);
}

#[test]
fn creating_an_instance_reads_no_other_relation() {
    let mut plan = fixture();
    let before = verb(&plan).unwrap().relations;
    plan.handlers
        .get_mut(&HANDLER)
        .unwrap()
        .effects
        .creates_instances
        .insert(SubPlanUseId(0));
    assert_eq!(verb(&plan).unwrap().relations, before);
}

#[test]
fn a_reviewed_writer_needs_the_mounted_template() {
    let mut plan = fixture();
    plan.interface.reviewed_writers.insert(HANDLER);
    let named = verb(&plan).unwrap();
    assert!(named.relations.contains(&REL));
    assert!(!named.appends.contains(&REL));
    plan.views.get_mut(&VIEW).unwrap().template = None;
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
    assert!(verb(&plan).unwrap().references.contains(&REL));
    plan.relations.clear();
    assert!(verb(&plan).is_none());
}

#[test]
fn a_missing_lock_cannot_identify_the_singletons() {
    assert!(
        scanned(
            &fixture(),
            None,
            Default::default(),
            Default::default(),
            false,
            true,
            &Default::default()
        )
        .is_none()
    );
}

#[test]
fn an_invalid_lock_cannot_identify_the_singletons() {
    for bad in [&b"{}"[..], &[255]] {
        assert!(
            scanned(
                &fixture(),
                Some(bad),
                Default::default(),
                Default::default(),
                false,
                true,
                &Default::default()
            )
            .is_none()
        );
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
    assert!(view(&plan, VIEW, &[], None, &Default::default()).is_none());
    // An unrelated direct append can still use the occurrence index.
    assert!(loaded(&plan, Some(lock().as_bytes()), verb(&plan).unwrap(), None).is_some());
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
    assert!(
        scanned(
            &plan,
            Some(lock().as_bytes()),
            [REL].into(),
            Default::default(),
            false,
            true,
            &Default::default()
        )
        .is_none()
    );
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
    let load = loaded(&plan, Some(lock().as_bytes()), verb(&plan).unwrap(), None).unwrap();
    assert!(load.appends.contains(&REL));
    assert!(!load.scan(REL, false));
    assert!(load.scan(REL, true));
}

#[test]
fn a_handler_can_read_a_selection_supplied_by_the_tab() {
    let (plan, lock) = compile(
        r#"
import {pattern, handler, type PatternState, type PerSession, type Default} from "@commonfabric/pattern-language";
interface Item {title: string}
interface State {items: Default<Item[], []>; selected?: PerSession<Item>; said: Default<string, "">}
const tell = handler<void, State>((_, s) => {s.said = s.selected?.title ?? "none";});
export const Feed = pattern((s: PatternState<State>) => ({tell: tell(s), said: s.said}));
"#,
    );
    let items = RelationId(lock.relations.active["entry#Feed.items"]);
    let tell = HandlerId(lock.handlers.active["entry#tell"]);
    let named = handler(&plan, tell, Default::default(), false).unwrap();
    let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), named, None).unwrap();
    assert!(load.scan(items, false));
}

#[test]
fn a_mark_needs_only_its_row_unless_it_also_counts_the_list() {
    let (plan, lock) = compile(
        r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
interface Item {marks: number}
interface State {items: Default<Item[], []>}
const mark = handler<{item: Item}, State>(({item}, s) => {
    if (s.items.includes(item)) item.marks += 1;
});
const count = handler<{item: Item}, State>(({item}, s) => {
    if (s.items.includes(item)) item.marks = s.items.length;
});
export const Feed = pattern((s: PatternState<State>) => ({mark: mark(s), count: count(s)}));
"#,
    );
    let items = RelationId(lock.relations.active["entry#Feed.items"]);
    for (name, point) in [("entry#mark", true), ("entry#count", false)] {
        let id = HandlerId(lock.handlers.active[name]);
        use commonfabric_core_protocol::argument::{Argument, encode_arguments};
        let mut message = crate::protocol::EventMessage {
            client_event_id: vec![9; 32],
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: None,
            handler: id.0,
            created_at_ms: 0.0,
            owning_row: Some(vec![7; 32]),
            arguments: encode_arguments(&[(0, Argument::Row(items.0, [7; 32]))].into()).unwrap(),
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        };
        let json = lock.to_json().unwrap();
        let target = |message: &crate::protocol::EventMessage| {
            event_row(&plan, id, message, Some(json.as_bytes()))
        };
        assert_eq!(target(&message), point.then_some((items, [7; 32])));
        message.owning_row = Some(vec![8; 32]);
        assert_eq!(target(&message), None);
        message.owning_row = Some(vec![7; 32]);
        message.dependencies.push(vec![3; 32]);
        assert_eq!(target(&message), None);
    }
}

#[test]
fn an_argument_target_is_read_beside_an_append() {
    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = REF;
    let names = handler(&plan, HANDLER, [[7; 32]].into(), false).unwrap();
    let load = loaded(&plan, Some(lock().as_bytes()), names, None).unwrap();
    assert!(!load.scan(REL, false));
    assert!(load.appends.contains(&REL));
    assert!(load.referenced.contains(&REL));
    assert_eq!(load.arguments, [[7; 32]].into());
}

#[test]
fn an_already_loaded_note_still_brings_in_the_item_it_references() {
    let (plan, lock) = compile(
        r#"
import {pattern, type PatternState, type Default} from "@commonfabric/pattern-language";
interface Item {title: string}
interface Note {about: Item}
interface State {items: Default<Item[], []>; notes: Default<Note[], []>; selected?: Note}
export const Feed = pattern((s: PatternState<State>) => ({title: s.selected?.about.title}));
"#,
    );
    let items = RelationId(lock.relations.active["entry#Feed.items"]);
    let notes = RelationId(lock.relations.active["entry#Feed.notes"]);
    let names = Named::rows(Default::default());
    let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), names, None).unwrap();
    let selected = *load.singletons.first().unwrap();
    let referring = |relation: RelationId, field: &str, id, target| {
        let mut row = empty([id; 32], [1; 32], 0, &[]);
        row.fields.insert(
            lock.fields[&relation.0].active[field],
            Value::Ref([target; 32]),
        );
        ConfirmedRow {
            relation,
            row: row.into(),
        }
    };
    for (present, target) in [(true, 3), (true, 2), (false, 2)] {
        // IDs are local to a relation. A note and an item can have the
        // same ID, whether the note was in the window or arrives here.
        let mut rows = vec![referring(selected, "selected", 1, 2)];
        if present {
            rows.push(referring(notes, "about", 2, target));
        }
        let complete = load
            .include_references(
                &mut rows,
                |_| Ok(Vec::new()),
                |relation, id| {
                    if relation == notes && *id == [2; 32] {
                        assert!(!present);
                        return Ok(Some(referring(notes, "about", 2, target).row));
                    }
                    Ok((relation == items && *id == [target; 32])
                        .then(|| empty(*id, [1; 32], 0, &[]).into()))
                },
            )
            .unwrap();
        assert!(complete);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .any(|r| r.relation == notes && r.row.id == [2; 32])
        );
        assert!(
            rows.iter()
                .any(|r| r.relation == items && r.row.id == [target; 32])
        );
    }
}

#[test]
fn a_reference_cycle_ends_and_a_long_chain_asks_for_a_scan() {
    use crate::exec_core::demand::SUPPORT_LOOKUPS;

    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = REF;
    let id = |n: usize| {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&(n as u64).to_be_bytes());
        bytes
    };
    let names = handler(&plan, HANDLER, [id(0)].into(), false).unwrap();
    let load = loaded(&plan, Some(lock().as_bytes()), names, None).unwrap();
    for length in [2, SUPPORT_LOOKUPS + 1] {
        let mut reads = 0;
        let complete = load
            .include_references(
                &mut vec![],
                |_| Ok(Vec::new()),
                |_, key| {
                    assert_eq!(key, &id(reads));
                    reads += 1;
                    let mut row = empty(*key, [1; 32], 0, &[]);
                    row.fields.insert(0, Value::Ref(id(reads % length)));
                    Ok(Some(row.into()))
                },
            )
            .unwrap();
        assert_eq!(complete, length <= SUPPORT_LOOKUPS);
        assert_eq!(reads, length.min(SUPPORT_LOOKUPS));
    }
}

fn window() -> SortedWindow {
    SortedWindow {
        first: None,
        relation: REL,
        index: Index::Declared(1),
        rows: Some(1),
        tests: vec![],
        unconditional: 0,
        conditional: false,
        sorted: true,
    }
}

#[test]
fn a_mixed_template_needs_a_bounded_order_for_each_collection() {
    let other = RelationId(REL.0 + 1);
    let mut named = Named {
        posting_query: None,
        seeks: Default::default(),
        relations: [REL, other].into(),
        windows: [(REL, window())].into(),
        search: None,
        appends: Default::default(),
        references: Default::default(),
        arguments: Default::default(),
        evaluates: true,
        composes: true,
        text_edits: true,
    };
    assert!(!named.independent_windows());
    let mut page = window();
    page.relation = other;
    named.windows.insert(other, page);
    assert!(named.independent_windows());
    named.windows.get_mut(&other).unwrap().rows = None;
    assert!(!named.independent_windows());
}

#[test]
fn a_second_use_of_a_window_relation_requires_all_rows() {
    let plan = fixture();
    let names = Named {
        posting_query: None,
        seeks: Default::default(),
        relations: [REL].into(),
        windows: [(REL, window())].into(),
        search: None,
        appends: Default::default(),
        references: Default::default(),
        arguments: Default::default(),
        evaluates: true,
        composes: true,
        text_edits: true,
    };
    let mut lock = PlanLock::new("01".repeat(32)).unwrap();
    lock.relations.active.insert("root/PerSpace".into(), REL.0);
    lock.fields.entry(REL.0).or_default();
    let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), names, None).unwrap();
    assert!(load.windows.is_empty());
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
                let mut row = empty([i + 1; 32], [u8::from(i == skipped); 32], 0, &indexes);
                row.fields
                    .insert(KEY.0, Value::Number(Number::new(number).bits()));
                row.visibility.insert(window().index, class);
                write.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let clearance = Clearance::new(&make_principal(42, &[]), &[], labels.position(), None);
    store
        .read(|s| {
            let viewer = Viewer {
                store: &labels,
                clearance: &clearance,
                has_read_grant: false,
                grant: None,
            };
            window_rows(
                s,
                &viewer,
                key,
                &window(),
                42,
                RowScope::space([1; 32]),
                &[],
            )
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
fn foreign_rows_do_not_exhaust_the_window() {
    assert_eq!(seek(1.0, false, 70).unwrap()[0].id, [71; 32]);
}

#[test]
fn an_offline_execution_loads_the_complete_projection() {
    assert!(direct(None::<()>, Some(()), false).is_none());
}

#[test]
fn an_event_without_a_session_has_no_direct_projection() {
    assert!(direct(Some(()), None::<()>, false).is_none());
}

#[test]
fn a_branch_needs_the_branch_projection() {
    assert!(direct(Some(()), Some(()), true).is_none());
}

#[test]
fn configured_bindings_override_an_indexed_read() {
    let plan = fixture();
    let mut names = verb(&plan).unwrap();
    names.windows.insert(REL, window());
    let load = loaded(&plan, None, names, Some(&[[0, REL.0, KEY.0]])).unwrap();
    assert!(load.windows.is_empty());
    assert!(load.scanned.contains(&REL));
}

#[test]
fn a_grant_needs_the_second_row_check() {
    assert!(!bounded(true, || true));
}

#[test]
fn one_inadmissible_class_requires_all_rows() {
    assert!(!bounded(false, || false));
}

#[test]
fn a_direct_local_verb_is_bounded() {
    assert!(direct(Some(()), Some(()), false).is_some() && bounded(false, || true));
}

#[test]
fn an_unresolved_class_requires_all_rows() {
    assert!(!portable_class(1, None));
}

#[test]
fn an_exchange_needs_the_per_row_check() {
    use commonfabric_core_kernel::{ExchangeUnit, FactoredLabel};
    let unit = ExchangeUnit::new(vec![vec![Atom::User("reader".into())]], vec![], vec![]).unwrap();
    let label = FactoredLabel::new(Label::default(), vec![unit]).unwrap();
    assert!(!portable_class(1, Some(&label)));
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
    assert!(portable_class(1, Some(&label)));
    assert!(!portable_class(0, Some(&label)));
}

#[test]
fn a_missing_view_has_no_relation_summary() {
    assert!(view(&fixture(), ViewId(42), &[], None, &Default::default()).is_none());
}

#[test]
fn a_missing_handler_has_no_effect_summary() {
    assert!(handler(&fixture(), HandlerId(42), Default::default(), false).is_none());
}

#[test]
fn a_missing_relation_has_no_source_summary() {
    assert!(
        scanned(
            &fixture(),
            Some(lock().as_bytes()),
            [RelationId(42)].into(),
            Default::default(),
            false,
            true,
            &Default::default(),
        )
        .is_none()
    );
}

#[test]
fn a_missing_argument_type_has_no_known_reference_targets() {
    let mut plan = fixture();
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = TypeId(1000);
    assert!(verb(&plan).is_none());
}

fn ordered_fixture() -> (Store, RelationKey, LabelStore) {
    install_ordered(Store::open_in_memory().unwrap())
}

fn install_ordered(store: Store) -> (Store, RelationKey, LabelStore) {
    install_grouped(store, false)
}

/// `optional` says that a row may lack the key.
fn install_grouped(mut store: Store, optional: bool) -> (Store, RelationKey, LabelStore) {
    let mut plan = fixture();
    plan.types[INT.0 as usize] = TypeDef::Number;
    plan.types[ROW.0 as usize] = plan.types[GROUP.0 as usize].clone();
    let def = plan.relations.get_mut(&REL).unwrap();
    def.fields.insert(COUNT, def.fields[&KEY].clone());
    def.fields.get_mut(&KEY).unwrap().ty.optional = optional;
    let mut keys = commonfabric_core_verify::sorted_window_key(COUNT, Direction::Descending);
    def.indexes
        .insert(SearchIndexId(2), IndexDef::Ordered { keys: keys.clone() });
    keys.insert(
        0,
        OrderKey {
            column: OrderColumn::Field { field: KEY },
            direction: Direction::Ascending,
        },
    );
    def.indexes
        .insert(SearchIndexId(1), IndexDef::Ordered { keys });
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    store.install_plan(&plan).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            tx.intern_class(Label::default())?;
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                ..Default::default()
            })
        })
        .unwrap();
    (store, key, labels)
}

fn ordered_row(indexes: &[Index], n: u64, rank: f64) -> Row {
    let mut id = [0; 32];
    id[..8].copy_from_slice(&n.to_be_bytes());
    let mut row = empty(id, [1; 32], 0, indexes);
    row.occurrence = Some(n.to_be_bytes().to_vec());
    row.fields.insert(KEY.0, Value::number(1.));
    row.fields.insert(COUNT.0, Value::number(rank));
    row
}

/// Commits a change of one row, so that the change index names the row too.
fn commit(store: &mut Store, key: RelationKey, id: [u8; 32], row: Option<Row>) {
    let mut sequencer = Sequencer::open(store, Default::default()).unwrap();
    let event = QueuedEvent {
        ingress: sequencer.durable().batch + 1,
        principal: [1; 32],
        target: vec![1],
        retry_key: None,
        plan_hash: [0; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 0,
        random_seed: [0; 32],
        provenance: None,
    };
    let mut write = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        match &row {
            Some(row) => overlay.upserts.push((key, row.clone())),
            None => overlay.deletes.push((key, id)),
        }
        Ok(overlay)
    };
    sequencer
        .submit(vec![event], &mut write, Default::default())
        .unwrap();
}

fn page(store: &Store, key: RelationKey, viewer: &Viewer<'_>, count: u32) -> Option<Vec<Row>> {
    reader_page(&mut store.reader().unwrap(), key, viewer, count)
}

fn reader_page(
    reader: &mut Reader,
    key: RelationKey,
    viewer: &Viewer<'_>,
    count: u32,
) -> Option<Vec<Row>> {
    let window = SortedWindow {
        rows: Some(count),
        tests: vec![(KEY, Bound::Value(Value::number(1.)))],
        unconditional: 1,
        ..window()
    };
    reader
        .read(|s| {
            window_rows(
                s,
                viewer,
                key,
                &window,
                42,
                RowScope::space([1; 32]),
                &[Some(Value::number(1.))],
            )
        })
        .unwrap()
}

#[test]
fn t_view_26_expiry_in_the_current_second_and_ties_in_input_order() {
    let (mut store, key, labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|w| {
            for (id, expiry) in [(1, 41), (2, 42), (3, 43), (4, 44)] {
                let mut row = ordered_row(&indexes, id, 8.);
                row.expiry = Some(commonfabric_core_store::TimestampSecs(expiry));
                row.occurrence = Some((5 - id).to_be_bytes().to_vec());
                w.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let clearance = Clearance::new(&make_principal(42, &[]), &[], labels.position(), None);
    let viewer = Viewer {
        store: &labels,
        clearance: &clearance,
        has_read_grant: false,
        grant: None,
    };
    let found = page(&store, key, &viewer, 3).unwrap();
    assert_eq!(found.iter().map(|r| r.id[7]).collect::<Vec<_>>(), [4, 3, 2]);
    store
        .write(|w| w.upsert(key, &ordered_row(&indexes, 5, f64::NAN)))
        .unwrap();
    // A NaN requires the comparator over the complete equal range.
    assert_eq!(page(&store, key, &viewer, 2).unwrap().len(), 4);
}

#[test]
fn t_view_26_clearance_and_read_bound_both_apply_to_each_index_class() {
    let (mut store, key, labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|w| {
            w.upsert(key, &ordered_row(&indexes, 1, 1.))?;
            let mut secret = ordered_row(&indexes, 2, 2.);
            secret.field_labels.insert(COUNT.0, 1);
            secret.visibility.insert(window().index, 1);
            w.upsert(key, &secret)
        })
        .unwrap();
    let nobody = ReadLimit::default();
    let clearance = |facts: &[Atom], limit| {
        Clearance::new(&make_principal(42, facts), &[], labels.position(), limit)
    };
    let person = [Atom::User("reader".into())];
    let [public, reader] = [clearance(&[], None), clearance(&person, None)];
    let limited = clearance(&person, Some(&nobody));
    let mut viewer = Viewer {
        store: &labels,
        clearance: &public,
        has_read_grant: false,
        grant: None,
    };
    let mut connection = store.reader().unwrap();
    connection.take_work();
    assert!(reader_page(&mut connection, key, &viewer, 2).is_none());
    assert_eq!(connection.take_work().rows_decoded, 0);
    viewer.has_read_grant = true;
    viewer.grant = Some(&limited);
    assert!(viewer.admits_projection_class(0));
    assert!(!viewer.admits_projection_class(1));
    assert!(page(&store, key, &viewer, 2).is_none());
    viewer.grant = Some(&reader);
    assert!(viewer.admits_projection_class(1));
    assert_eq!(page(&store, key, &viewer, 2).unwrap().len(), 2);
    viewer.grant = None;
    viewer.clearance = &limited;
    assert!(!viewer.admits_projection_class(1));
    assert!(page(&store, key, &viewer, 2).is_none());
    viewer.clearance = &reader;
    assert_eq!(page(&store, key, &viewer, 2).unwrap().len(), 2);
}

// T-STORE-9 and T-VIEW-5 use the binding's independent SQLite counters.
#[test]
fn t_view_5_first_repeated_after_write_and_new_viewer_read_only_the_window() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path().join("windows.sqlite")).unwrap();
    check_work(store, &[100, 1_000, 10_000]);
}

#[test]
#[ignore = "large-store scale run"]
fn t_store_9_million_row_window() {
    check_work(
        Store::open_in_memory().unwrap(),
        &[100, 1_000, 10_000, 100_000, 215_000, 1_000_000],
    );
}

fn check_work(store: Store, sizes: &[u64]) {
    let (mut store, key, labels) = install_ordered(store);
    let indexes = store.indexes(key).unwrap();
    let mut start = 0;
    for &size in sizes {
        if size == 1_000 {
            // The small window uses all 100 rows. From 1,000 on exactly
            // one row in ten holds the requested key (T-VIEW-26).
            start = 0;
        }
        for first in (start..size).step_by(256) {
            store
                .write(|w| {
                    for n in first..size.min(first + 256) {
                        let mut row = ordered_row(&indexes, n, n as f64);
                        if size > 100 && n % 10 != 0 {
                            row.fields.insert(KEY.0, Value::number(2.));
                        }
                        w.upsert(key, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        start = size;
        let check = |reader: &mut Reader, actor: &str, rank: f64, phase: &str| {
            let clearance = Clearance::new(
                &make_principal(42, &[Atom::User(actor.into())]),
                &[],
                labels.position(),
                None,
            );
            let viewer = Viewer {
                store: &labels,
                clearance: &clearance,
                has_read_grant: false,
                grant: None,
            };
            reader.take_work();
            let found = reader_page(reader, key, &viewer, 50).unwrap();
            let work = reader.take_work();
            eprintln!("{size} {phase} {work:?}");
            assert_eq!(found.len(), 50);
            assert_eq!(found[0].fields[&COUNT.0], Value::number(rank));
            assert_eq!(work.rows_decoded, 50, "{size} {work:?}");
            assert!(
                work.rows_read <= 54 && work.pages_read <= 110 && work.read_steps < 6000,
                "{size} {work:?}"
            );
            assert_eq!(work.read_sorts, 0);
        };
        let mut reader = store.reader().unwrap();
        reader.read(|_| Ok(())).unwrap();
        let top = if size == 100 { 99 } else { size - 10 };
        check(&mut reader, "reader", top as f64, "first");
        check(&mut reader, "reader", top as f64, "repeat");
        store
            .write(|w| w.upsert(key, &ordered_row(&indexes, 0, size as f64)))
            .unwrap();
        check(&mut reader, "reader", size as f64, "after_write");
        let mut fresh = store.reader().unwrap();
        fresh.read(|_| Ok(())).unwrap();
        check(&mut fresh, "other", size as f64, "new_viewer");
    }
}

#[test]
fn t_view_26_merged_class_heads_and_resumed_seeks_stay_in_scope() {
    let (mut store, key, mut labels) = ordered_fixture();
    let both = labels
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![
                    Atom::User("reader".into()),
                    Atom::User("other".into()),
                ]],
                ..Default::default()
            })
        })
        .unwrap();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|w| {
            for n in 1..=200 {
                let mut row = ordered_row(&indexes, n, n as f64);
                if n % 2 == 0 {
                    row.labels.existence = 1;
                    for class in row.visibility.values_mut() {
                        *class = 1;
                    }
                }
                if n == 198 || n == 197 {
                    row.owner = [2; 32];
                }
                if n == 196 {
                    row.expiry = Some(commonfabric_core_store::TimestampSecs(41));
                }
                w.upsert(key, &row)?;
            }
            // This class has one row of the owner, without the requested key.
            let mut row = ordered_row(&indexes, 201, 201.);
            row.fields.insert(KEY.0, Value::number(2.));
            row.labels.existence = both;
            for class in row.visibility.values_mut() {
                *class = both;
            }
            w.upsert(key, &row)?;
            Ok(())
        })
        .unwrap();
    let reader = Clearance::new(
        &make_principal(42, &[Atom::User("reader".into())]),
        &[],
        labels.position(),
        None,
    );
    let viewer = Viewer {
        store: &labels,
        clearance: &reader,
        has_read_grant: false,
        grant: None,
    };
    let mut connection = store.reader().unwrap();
    connection.take_work();
    let mut candidates = reader_page(&mut connection, key, &viewer, 50).unwrap();
    let work = connection.take_work();
    assert_eq!(work.rows_decoded, 52);
    assert_eq!(work.read_sorts, 0, "{work:?}");
    candidates.sort_by_key(|r| std::cmp::Reverse(r.id));
    // A class without a match passes one row on, for the evaluator to refuse.
    assert_eq!(candidates.remove(0).id[7], 201);
    let expected = (148..=200)
        .rev()
        .filter(|n| ![196, 197, 198].contains(n))
        .collect::<Vec<u8>>();
    assert_eq!(
        candidates
            .iter()
            .take(50)
            .map(|r| r.id[7])
            .collect::<Vec<_>>(),
        expected
    );
}

fn compile(source: &str) -> (ExecutablePlan, PlanLock) {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) =
        commonfabric_core_ir::plan::decode_hashed_executable(&compiled.plan_bytes).unwrap();
    (plan, compiled.updated_lock)
}

/// The two fields together select one row per hundred, including both
/// representations of zero. A write moves one more row into that range.
#[test]
fn a_compound_filter_decodes_only_its_matches() {
    let (plan, lock) = compile(
        r#"
import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
type Item = {room:number,open:boolean};
export const Feed=pattern((s:PatternState<{items:Default<Item[],[]>}>)=>({
    positive:s.items.filter(r=>r.room===0&&r.open),
    negative:s.items.filter(r=>r.room===-0&&r.open),
    nan:s.items.filter(r=>r.room===NaN&&r.open),
}));"#,
    );
    let relation = RelationId(lock.relations.active["entry#Feed.items"]);
    let fields = &lock.fields[&relation.0].active;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&plan).unwrap();
    let mut classes = LabelStore::open(&store).unwrap();
    classes
        .write(&mut store, |tx| tx.intern_class(Label::default()))
        .unwrap();
    let clearance = Clearance::new(&make_principal(42, &[]), &[], classes.position(), None);
    let viewer = Viewer {
        store: &classes,
        clearance: &clearance,
        has_read_grant: false,
        grant: None,
    };
    let indexes = store.indexes(key).unwrap();
    let owner = [1; 32];
    let row = |n: u64, opened| {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&n.to_be_bytes());
        let mut row = empty(id, owner, 0, &indexes);
        row.occurrence = Some(n.to_be_bytes().to_vec());
        let room = if !n.is_multiple_of(10) {
            1.
        } else if n.is_multiple_of(200) {
            -0.
        } else {
            0.
        };
        row.fields.insert(fields["room"], Value::number(room));
        row.fields.insert(fields["open"], Value::Bool(opened));
        row
    };
    let mut start = 0;
    for size in [100u64, 10_000] {
        for first in (start..size).step_by(256) {
            store
                .write(|w| {
                    for n in first..size.min(first + 256) {
                        w.upsert(key, &row(n, n % 100 < 10))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        start = size;
        for opened in [false, true] {
            store.write(|w| w.upsert(key, &row(10, opened))).unwrap();
            let (all, scan) = store.read_counted(|s| s.scan_relation(key)).unwrap();
            let matches = all.iter().filter(|r| {
                matches!(r.fields[&fields["room"]], Value::Number(bits) if f64::from_bits(bits) == 0.)
                    && r.fields[&fields["open"]] == Value::Bool(true)
            }).map(|r| r.id).collect::<BTreeSet<_>>();
            assert_eq!(scan.rows_decoded, size);
            assert_eq!(matches.len() as u64, size / 100 + u64::from(opened));
            for name in ["positive", "negative", "nan"] {
                let root = ViewId(lock.views.active[&format!("entry#Feed.{name}")]);
                let named = view(&plan, root, &[], None, &projected_windows(&plan)).unwrap();
                let window = &named.windows[&relation];
                let prefix = prefix(&plan, window, &Default::default(), &[], &viewer);
                if name == "nan" {
                    assert!(prefix.is_none());
                    continue;
                }
                let prefix = prefix.unwrap();
                let (rows, seek) = store
                    .read_counted(|s| {
                        window_rows(s, &viewer, key, window, 0, RowScope::space(owner), &prefix)
                    })
                    .unwrap();
                let rows = rows
                    .unwrap()
                    .into_iter()
                    .map(|r| r.id)
                    .collect::<BTreeSet<_>>();
                assert_eq!(rows, matches);
                assert_eq!(seek.rows_decoded, matches.len() as u64);
                eprintln!(
                    "{size} {name} opened={opened} decoded {} -> {}",
                    scan.rows_decoded, seek.rows_decoded
                );
            }
        }
    }
}

#[test]
fn scalar_bindings_load_separately_from_a_sorted_list() {
    let (plan, lock) = compile(
        r#"
import {pattern, UI, type PatternState, type Default, type PerUser} from "@commonfabric/pattern-language";
interface State {
  items: Default<{group: string; rank: number}[], []>;
  filter: PerUser<Default<string, "all">>;
}
export const Feed = pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <strong>{s.filter}</strong>
    {s.items.filter(i => i.group === s.filter).toSorted((a,b) => b.rank-a.rank)
      .slice(0,3).map(i => <p>{i.rank}</p>)}
  </main>
}));"#,
    );
    let root = ViewId(lock.views.active["entry#Feed.[UI]"]);
    let items = RelationId(lock.relations.active["entry#Feed.items"]);
    let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
    assert_eq!(named.relations, [items].into());
    assert!(named.independent_windows());
    let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), named, None).unwrap();
    let scalars = singletons(&plan, &lock)
        .map(|(_, _, id, _)| id)
        .collect::<BTreeSet<_>>();
    assert_eq!(scalars.len(), 1);
    assert_eq!(load.scanned, scalars);
    assert_eq!(load.windows[&items].rows, Some(3));
}

#[test]
fn a_window_loads_every_row_only_if_the_shared_value_reads_them() {
    for (value, rows) in [
        (
            r#"["low", "medium", "high"].map(name => name.length)"#,
            Some(3),
        ),
        ("s.items.map(item => item.rank)", None),
    ] {
        let (plan, lock) = compile(&format!(
            r#"
import {{pattern, UI, type PatternState, type Default}} from "@commonfabric/pattern-language";
interface State {{ items: Default<{{rank: number}}[], []> }}
export const Feed = pattern((s: PatternState<State>) => {{
  const sizes = {value};
  return {{
    [UI]: <main>{{s.items.toSorted((a,b) => b.rank-a.rank).slice(0,3)
      .map(i => <p>{{sizes.filter(size => size > 2).length}}</p>)}}</main>
  }};
}});"#
        ));
        let root = ViewId(lock.views.active["entry#Feed.[UI]"]);
        let items = RelationId(lock.relations.active["entry#Feed.items"]);
        let shares = plan
            .queries
            .values()
            .flat_map(|query| &query.nodes)
            .any(|node| {
                matches!(&node.operator, Operator::Project { arguments, .. }
                    if QueryArgument::shared_function(arguments).is_some())
            });
        assert!(shares);
        let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
        let loaded = named.windows.get(&items).and_then(|window| window.rows);
        assert_eq!(loaded, rows, "{value}");
    }
}

#[test]
fn a_window_whose_rows_are_mapped_first_loads_only_them() {
    for (maps, rows) in [
        (".map(i => ({rank: i.rank, n: 0}))", Some(3)),
        (
            ".map(i => ({rank: i.rank * 2, n: 1})).map(i => ({rank: i.rank, n: i.n + 1}))",
            Some(3),
        ),
        (".map(i => ({rank: i.rank, n: s.items.length}))", None),
        (
            ".map(i => ({rank: i.rank, n: s.items.filter(j => j.rank > i.rank).length}))",
            None,
        ),
    ] {
        let (plan, lock) = compile(&format!(
            r#"
import {{pattern, UI, type PatternState, type Default}} from "@commonfabric/pattern-language";
interface State {{ items: Default<{{rank: number}}[], []> }}
export const Feed = pattern((s: PatternState<State>) => ({{
  [UI]: <main>{{s.items.toSorted((a,b) => b.rank-a.rank).slice(0,3)
    {maps}.map(i => <p>{{i.rank}} {{i.n}}</p>)}}</main>
}}));"#
        ));
        let root = ViewId(lock.views.active["entry#Feed.[UI]"]);
        let items = RelationId(lock.relations.active["entry#Feed.items"]);
        let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
        let loaded = named.windows.get(&items).and_then(|window| window.rows);
        assert_eq!(loaded, rows, "{maps}");
    }
}

#[test]
fn a_map_with_a_captured_input_between_maps_keeps_the_full_scan() {
    let (plan, lock) = compile(
        r#"
import {pattern, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
interface State {items: Default<{at: number; title: string}[], []>; suffix: Default<string, "!">}
export const Feed = pattern((s: PatternState<State>) => ({
  [UI]: <main>{s.items.toSorted((a,b) => b.at-a.at).slice(0,3)
    .map(i => i.title).map(title => title+s.suffix).map(title => <p>{title}</p>)}</main>
}));
"#,
    );
    let root = ViewId(lock.views.active["entry#Feed.[UI]"]);
    let items = RelationId(lock.relations.active["entry#Feed.items"]);
    let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
    assert!(!named.windows.contains_key(&items));
    assert!(plan.interface.index_reads.is_empty());
}

#[test]
fn a_window_and_a_selected_title_load_only_the_window_and_the_chosen_row() {
    let optional = "PerUser<Item | undefined>";
    for (selection, expression, extra, scan) in [
        (optional, "s.selected?.title", "", false),
        (
            "Item",
            r#"isUnavailable(s.selected.title) ? "missing" : s.selected.title"#,
            "",
            false,
        ),
        (
            optional,
            "s.selected?.title",
            "<b>{s.items.length}</b>",
            true,
        ),
    ] {
        let (plan, lock) = compile(&format!(
            r#"
import {{pattern, UI, isUnavailable, type PatternState, type PerUser, type Default}} from "@commonfabric/pattern-language";
interface Item {{title: string; at: number}}
interface State {{items: Default<Item[], []>; selected: {selection}}}
export const Feed = pattern((s: PatternState<State>) => ({{
  [UI]: <main><i>{{{expression}}}</i>{extra}
    {{s.items.toSorted((a,b) => b.at-a.at).slice(0,20).map(i => <p>{{i.title}}</p>)}}
  </main>
}}));"#
        ));
        let root = ViewId(lock.views.active["entry#Feed.[UI]"]);
        let items = RelationId(lock.relations.active["entry#Feed.items"]);
        let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
        assert_eq!(named.independent_windows(), !scan, "{expression}");
        let load = loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), named, None).unwrap();
        assert_eq!(load.scan(items, false), scan, "{expression}");
        assert_eq!(load.referenced.contains(&items), !scan, "{expression}");
        if !scan {
            assert_eq!(load.windows[&items].rows, Some(20));
            assert_eq!(load.scanned, load.singletons);
            if selection == optional {
                check_selected_row(&plan, &lock, items, &load);
            }
        }
    }
}

/// Counts the work of following the selection separately from reading the
/// twenty rows of the window. The titles together exceed 32 MiB.
fn check_selected_row(plan: &ExecutablePlan, lock: &PlanLock, items: RelationId, load: &Loaded) {
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(plan).unwrap();
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: items,
    };
    let indexes = store.indexes(key).unwrap();
    let fields = &lock.fields[&items.0].active;
    let id = |n: u64| {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&n.to_be_bytes());
        bytes
    };
    let title = |n: u64| Value::text(&format!("{n:017000}").as_str().into());
    for start in (0..2000).step_by(100) {
        store
            .write(|w| {
                for n in start..start + 100 {
                    let mut row = empty(id(n), [1; 32], 0, &indexes);
                    row.occurrence = Some(n.to_be_bytes().to_vec());
                    row.fields.insert(fields["at"], Value::number(n as f64));
                    row.fields.insert(fields["title"], title(n));
                    w.upsert(key, &row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    let selected = *load.singletons.first().unwrap();
    let mut input = empty([3; 32], [2; 32], 2, &[]);
    input.fields.insert(
        lock.fields[&selected.0].active["selected"],
        Value::Ref(id(7)),
    );
    let mut rows = vec![ConfirmedRow {
        relation: selected,
        row: input.clone().into(),
    }];
    let follow = |store: &Store, rows: &mut Vec<ConfirmedRow>| {
        let (complete, work) = store
            .read_counted(|s| {
                load.include_references(
                    rows,
                    |_| Ok(Vec::new()),
                    |relation, id| {
                        assert_eq!(relation, items);
                        Ok(s.get(key, id)?.map(Into::into))
                    },
                )
            })
            .unwrap();
        assert!(complete);
        work.rows_decoded
    };
    // Start with a fresh page whose selection lies inside the top twenty.
    input.fields.insert(
        lock.fields[&selected.0].active["selected"],
        Value::Ref(id(1997)),
    );
    let mut page = vec![ConfirmedRow {
        relation: selected,
        row: input.into(),
    }];
    store
        .read(|s| {
            for n in (1980..2000).rev() {
                page.push(ConfirmedRow {
                    relation: items,
                    row: s.get(key, &id(n))?.unwrap().into(),
                });
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(follow(&store, &mut page), 0);
    assert_eq!(page.len(), 21);

    assert_eq!(follow(&store, &mut rows), 1);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].row.fields[&fields["title"]], title(7));
    // A target already present in the page needs no second read.
    assert_eq!(follow(&store, &mut rows), 0);
    assert_eq!(rows.len(), 2);
    assert!(store.write(|w| w.delete(key, &id(7))).unwrap());
    rows.truncate(1);
    assert_eq!(follow(&store, &mut rows), 0);
    assert_eq!(rows.len(), 1);
}

/// The lock names a presence relation by its storage, and not by the scope
/// it shares with session fields (LANG-28).
#[test]
fn t_lang_28_a_presence_field_is_bound_to_its_input() {
    let source = r#"
        import {handler,pattern,present,type Presence,type PatternState,UI} from "@commonfabric/pattern-language";
        interface State { pointer:Presence<number> }
        const move=handler<void,State>((_,s)=>{s.pointer=3;});
        export const Board=pattern((s:PatternState<State>)=>({
            [UI]:<div><button onClick={move(s)}>move</button>{present(s.pointer).map(e=><span>{e.value}</span>)}</div>
        }));
    "#;
    let (plan, lock) = compile(source);
    let mut policy = commonfabric_core_exec::client::BrowserPolicy::default();
    crate::directory::application::bind_locked_inputs(
        &plan,
        &lock,
        &mut policy,
        &Default::default(),
        &mut vec![],
        &commonfabric_core_kernel::LabelDictionary::new().public(),
    )
    .unwrap();
    assert!(!plan.inputs.is_empty());
    let unbound = plan
        .inputs
        .keys()
        .filter(|input| !policy.inputs.contains_key(input))
        .collect::<Vec<_>>();
    assert!(unbound.is_empty(), "inputs with no field: {unbound:?}");
}

#[test]
fn t_view_26_first_rows_complete_ties_and_replace_winners() {
    let (mut store, key, _labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    let query = SortedWindow {
        index: Index::Declared(2),
        first: Some(commonfabric_core_exec::eval::indexed::groups::FirstRows {
            grouped: Index::Declared(1),
            demand: Default::default(),
        }),
        ..window()
    };
    let read = |store: &Store| {
        store
            .reader()
            .unwrap()
            .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|r| r.id[7])
            .collect::<Vec<_>>()
    };
    assert!(read(&store).is_empty());
    let put = |store: &mut Store, id, group, rank, class| {
        let mut row = ordered_row(&indexes, id, rank);
        row.fields.insert(KEY.0, Value::number(group));
        for c in row.visibility.values_mut() {
            *c = class;
        }
        row.labels.existence = class;
        store.write(|w| w.upsert(key, &row)).unwrap();
    };
    put(&mut store, 1, 1., 1., 0);
    put(&mut store, 2, 2., 5., 1);
    put(&mut store, 3, 1., 5., 0);
    assert_eq!(read(&store), [3]);
    put(&mut store, 4, 2., 8., 0);
    assert_eq!(read(&store), [4]);
}

#[test]
fn t_view_26_dominant_group_builds_once_and_decodes_only_the_window() {
    let (mut store, key, _labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|w| {
            for n in 1..=10_050 {
                let mut row = ordered_row(&indexes, n, n as f64);
                row.fields.insert(KEY.0, Value::number(n.min(51) as f64));
                w.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let query = SortedWindow {
        rows: Some(50),
        index: Index::Declared(2),
        first: Some(commonfabric_core_exec::eval::indexed::groups::FirstRows {
            grouped: Index::Declared(1),
            demand: Default::default(),
        }),
        ..window()
    };
    // The first sequencer of a store adds a table, and a change of the tables
    // builds the order again.
    Sequencer::open(&mut store, Default::default()).unwrap();
    let mut connection = store.reader().unwrap();
    connection.take_work();
    for turn in 0..2 {
        let rows = connection
            .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
            .unwrap()
            .unwrap();
        assert_eq!(rows.len(), 50);
        assert_eq!(&rows[0].id[..8], &10050u64.to_be_bytes());
        assert_eq!(rows[1].id[7], 50);
        assert_eq!(rows[49].id[7], 2);
        let work = connection.take_work();
        assert_eq!(work.rows_decoded, 50);
        assert_eq!(work.combined_builds, u64::from(turn == 0));
        // The build seeks each next group in the index and reads none whole.
        assert_eq!(work.read_sorts, 0, "{work:?}");
        let limit = if turn == 0 { 1_500 } else { 100 };
        assert!(work.rows_read < limit, "{work:?}");
    }
    let mut replacement = ordered_row(&indexes, 1, 20_000.);
    replacement.fields.insert(KEY.0, Value::number(1.));
    store.write(|w| w.upsert(key, &replacement)).unwrap();
    let rows = connection
        .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
        .unwrap()
        .unwrap();
    assert_eq!(rows[0].id, replacement.id);
    assert_eq!(&rows[1].id[..8], &10050u64.to_be_bytes());

    // After a new first row arrives in the large group, a read takes only the
    // head of the group.
    let mut arrival = ordered_row(&indexes, 10_051, 30_000.);
    arrival.fields.insert(KEY.0, Value::number(51.));
    commit(&mut store, key, arrival.id, Some(arrival.clone()));
    connection.take_work();
    let rows = connection
        .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
        .unwrap()
        .unwrap();
    assert_eq!([rows[0].id, rows[1].id], [arrival.id, replacement.id]);
    let work = connection.take_work();
    assert!(
        work.combined_builds == 0 && work.rows_read < 100,
        "{work:?}"
    );

    // The first row of one group becomes the first row of another one, and is
    // then deleted.
    arrival.fields.insert(KEY.0, Value::number(1.));
    for (row, first) in [(Some(arrival.clone()), arrival.id), (None, replacement.id)] {
        commit(&mut store, key, arrival.id, row);
        let rows = connection
            .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
            .unwrap()
            .unwrap();
        assert_eq!(rows[0].id, first);
        assert_eq!(&rows[1].id[..8], &10050u64.to_be_bytes());
    }
}

/// Compares the first row of each group with a plain recomputation after
/// random commits, where the rank of a row is one of `ranks` values.
fn check_first_rows(ranks: u64) -> [u64; 2] {
    const GROUPS: u64 = 10;
    let (mut store, key, _labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    let query = |rows, demand| SortedWindow {
        rows: Some(rows),
        index: Index::Declared(2),
        first: Some(commonfabric_core_exec::eval::indexed::groups::FirstRows {
            grouped: Index::Declared(1),
            demand,
        }),
        ..window()
    };
    // Reads of either size keep one order of the groups and update it.
    let demand = commonfabric_core_exec::eval::indexed::groups::Demand::default();
    let mut seed = 1_u64;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    // The rank, the occurrence and the group of each row.
    let mut present = BTreeMap::<u64, (u64, u64, u64)>::new();
    let mut connection = store.reader().unwrap();
    let mut builds = [0; 2];
    for step in 0..400 {
        let n = random(150);
        if random(4) == 0 {
            if present.remove(&n).is_some() {
                let id = ordered_row(&indexes, n, 0.).id;
                commit(&mut store, key, id, None);
            }
        } else {
            let (rank, occurrence, group) = (random(ranks), random(1 << 20), random(GROUPS));
            let mut row = ordered_row(&indexes, n, rank as f64);
            row.occurrence = Some(occurrence.to_be_bytes().to_vec());
            row.fields.insert(KEY.0, Value::number(group as f64));
            let label = random(2) as u32;
            row.labels.existence = label;
            for class in row.visibility.values_mut() {
                *class = label;
            }
            commit(&mut store, key, row.id, Some(row));
            present.insert(n, (rank, occurrence, group));
        }
        // Some reads follow several commits.
        if random(3) == 0 {
            continue;
        }
        let mut groups = BTreeMap::<u64, Vec<(std::cmp::Reverse<u64>, u64, u64)>>::new();
        for (&n, &(rank, occurrence, group)) in &present {
            let rows = groups.entry(group).or_default();
            rows.push((std::cmp::Reverse(rank), occurrence, n));
        }
        let mut expected: Vec<_> = groups
            .into_values()
            .map(|rows| {
                let (rank, _, winner) = *rows.iter().min().unwrap();
                let first = rows.iter().map(|&(_, place, n)| (place, n)).min();
                (rank, first, winner)
            })
            .collect();
        expected.sort();
        for count in [3, 7] {
            for (kind, demand) in [demand.clone(), Default::default()].into_iter().enumerate() {
                connection.take_work();
                let found: Vec<_> = connection
                    .read(|s| {
                        query(count, demand)
                            .seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true)
                    })
                    .unwrap()
                    .unwrap()
                    .into_iter()
                    .map(|row| u64::from_be_bytes(row.id[..8].try_into().unwrap()))
                    .collect();
                let expected = expected.iter().take(count as usize);
                let expected: Vec<_> = expected.map(|&(_, _, winner)| winner).collect();
                assert_eq!(found, expected, "{ranks} ranks, step {step}, {count} rows");
                builds[kind] += connection.take_work().combined_builds;
            }
        }
    }
    builds
}

#[test]
fn t_view_26_first_rows_equal_a_recomputation_after_random_commits() {
    // With few ranks, most first rows are equal. With many, few are.
    for ranks in [4, 40] {
        // A read without a kept order builds one when its walk finds too few
        // groups. A kept order is rarely built again.
        let [held, fresh] = check_first_rows(ranks);
        assert!(
            0 < held && 2 * held < fresh,
            "{ranks} ranks: {held}, {fresh}"
        );
    }
}

/// Walks the groups of 2,000 rows from key to key, where `group` names the
/// key of each row, and checks that no step sorts. A query that groups by an
/// optional field does not read this way, but the store can.
fn check_group_walk(group: impl Fn(u64) -> Option<u64>) {
    use commonfabric_core_store::binding::groups::{Groups, Range};
    let (mut store, key, _) = install_grouped(Store::open_in_memory().unwrap(), true);
    let indexes = store.indexes(key).unwrap();
    let mut expected = BTreeMap::<u64, u64>::new();
    for first in (1..=2_000).step_by(250) {
        store
            .write(|w| {
                for n in first..first + 250 {
                    let mut row = ordered_row(&indexes, n, n as f64);
                    row.fields.remove(&KEY.0);
                    if let Some(group) = group(n) {
                        row.fields.insert(KEY.0, Value::number(group as f64));
                        // The highest rank comes first in its group.
                        expected.insert(group, n);
                    }
                    w.upsert(key, &row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    let groups = Groups {
        relation: key,
        scope: RowScope::space([1; 32]),
        time: 42,
        ordered: Index::Declared(2),
        grouped: Index::Declared(1),
    };
    let mut reader = store.reader().unwrap();
    reader.read(|_| Ok(())).unwrap();
    let mut previous: Option<Vec<u8>> = None;
    let mut found = Vec::new();
    loop {
        reader.take_work();
        let mut next = None;
        reader
            .read(|s| {
                groups.entries(s, 0, Range::Next(previous.as_deref()), |entry| {
                    next = Some(entry);
                    Ok(false)
                })
            })
            .unwrap();
        let work = reader.take_work();
        assert_eq!(work.read_sorts, 0, "{work:?}");
        assert!(work.rows_read < 5 && work.read_steps < 500, "{work:?}");
        let Some(entry) = next else { break };
        found.push(u64::from_be_bytes(
            entry.position.2[..8].try_into().unwrap(),
        ));
        previous = Some(entry.group);
    }
    assert_eq!(found, expected.into_values().collect::<Vec<_>>());
}

#[test]
fn t_view_26_the_next_group_is_one_seek_with_one_row_in_each_group() {
    check_group_walk(Some);
}

#[test]
fn t_view_26_the_next_group_is_one_seek_past_rows_without_a_key() {
    check_group_walk(|n| (n % 3 != 0).then_some(n % 40));
    check_group_walk(|_| None);
}

#[test]
fn an_oversized_group_fallback_is_discarded_after_serving_the_page() {
    let (mut store, key, _labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    store
        .write(|w| {
            for n in 1..=1024 {
                let mut row = ordered_row(&indexes, n, n as f64);
                // The highest ranks share one group and exhaust the bounded walk.
                row.fields.insert(KEY.0, Value::number(n.min(512) as f64));
                w.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let query = SortedWindow {
        rows: Some(2),
        index: Index::Declared(2),
        first: Some(commonfabric_core_exec::eval::indexed::groups::FirstRows {
            grouped: Index::Declared(1),
            demand: Default::default(),
        }),
        ..window()
    };
    let mut connection = store.reader().unwrap();
    connection.take_work();
    for _ in 0..2 {
        let rows = connection
            .read(|s| query.seek(s, key, RowScope::space([1; 32]), 42, &[], |_| true))
            .unwrap()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(&rows[0].id[..8], &1024u64.to_be_bytes());
        assert_eq!(&rows[1].id[..8], &511u64.to_be_bytes());
        assert_eq!(connection.take_work().combined_builds, 1);
    }
}

#[test]
fn t_view_26_first_rows_of_two_readable_classes_out_of_three() {
    use commonfabric_core_store::binding::groups::Groups;
    let (mut store, key, _labels) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    let grouped = Index::Declared(1);
    let ordered = Index::Declared(2);
    store
        .write(|w| {
            for (id, g, class) in [(1, 1., 0), (2, 1., 1), (3, 2., 0), (4, 1., 2), (5, 3., 2)] {
                let mut row = ordered_row(&indexes, id, id as f64);
                row.fields.insert(KEY.0, Value::number(g));
                row.visibility.insert(grouped, class);
                row.field_labels.insert(KEY.0, class);
                w.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let first = commonfabric_core_exec::eval::indexed::groups::FirstRows {
        grouped,
        demand: Default::default(),
    };
    let rows = store
        .read(|s| {
            first.readable(
                s,
                Groups {
                    relation: key,
                    scope: RowScope::space([1; 32]),
                    time: 42,
                    ordered,
                    grouped,
                },
                &[0],
                &[0, 1],
                50,
            )
        })
        .unwrap()
        .unwrap();
    assert_eq!(rows.iter().map(|r| r.id[7]).collect::<Vec<_>>(), [3, 2]);
    let strict = SortedWindow {
        index: ordered,
        first: Some(first),
        rows: Some(50),
        ..window()
    };
    assert!(
        store
            .read(
                |s| strict.seek(s, key, RowScope::space([1; 32]), 42, &[], |class| class
                    != 2)
            )
            .unwrap()
            .is_none()
    );
}

#[test]
fn t_view_26_withheld_groups_spend_the_order_walk_budget() {
    use commonfabric_core_store::binding::groups::Groups;
    let (mut store, key, _) = ordered_fixture();
    let indexes = store.indexes(key).unwrap();
    let grouped = Index::Declared(1);
    store
        .write(|writer| {
            for id in 1..=2000 {
                let mut row = ordered_row(&indexes, id, id as f64);
                row.fields.insert(KEY.0, Value::number(id as f64));
                if id > 2 {
                    row.visibility.insert(grouped, 1);
                    row.field_labels.insert(KEY.0, 1);
                }
                writer.upsert(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let first = commonfabric_core_exec::eval::indexed::groups::FirstRows {
        grouped,
        demand: Default::default(),
    };
    let mut reader = store.reader().unwrap();
    reader.take_work();
    let rows = reader
        .read(|s| {
            first.readable(
                s,
                Groups {
                    relation: key,
                    scope: RowScope::space([1; 32]),
                    time: 42,
                    ordered: Index::Declared(2),
                    grouped,
                },
                &[0],
                &[0],
                2,
            )
        })
        .unwrap()
        .unwrap();
    assert_eq!(rows.iter().map(|r| r.id[7]).collect::<Vec<_>>(), [2, 1]);
    let work = reader.take_work();
    assert_eq!(work.combined_builds, 1);
    assert_eq!(work.rows_decoded, 2);
    assert!(work.rows_read < 100 && work.read_steps < 5000, "{work:?}");
}

#[test]
fn windows_and_projection_admission_are_bounded_by_the_request() {
    let data = tempfile::tempdir().unwrap();
    let (mut store, key, labels) =
        install_ordered(Store::open(data.path().join("siblings.sqlite")).unwrap());
    let indexes = store.indexes(key).unwrap();
    let clearance = Clearance::new(&make_principal(42, &[]), &[], labels.position(), None);
    let viewer = Viewer {
        store: &labels,
        clearance: &clearance,
        has_read_grant: true,
        grant: None,
    };
    assert!(!viewer.admits_projection_class(1));
    let mut def = fixture().relations[&REL].clone();
    def.fields.insert(COUNT, def.fields[&KEY].clone());
    let cold = |store: &Store| {
        let mut reader = store.reader().unwrap();
        reader.read(|_| Ok(())).unwrap();
        reader.take_work();
        reader
    };
    let mut start = 0;
    for size in [1_000, 10_000, 100_000] {
        // Every sibling row has the requested key and sorts ahead of this page.
        for first in (start..size).step_by(512) {
            store
                .write(|w| {
                    for n in first..size.min(first + 512) {
                        let mut row = ordered_row(&indexes, n, 1e9 + n as f64);
                        row.owner = [2; 32];
                        w.upsert(key, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        start = size;
        let mut reader = cold(&store);
        assert!(
            reader
                .read(|s| viewer.projection_admitted(s, key, RowScope::space([2; 32]), &def))
                .unwrap()
        );
        let work = reader.take_work();
        eprintln!("{size} admission {work:?}");
        assert!(
            work.rows_read <= 4 && work.pages_read <= 16 && work.read_steps < 500,
            "{work:?}"
        );
        for own in [0, 60] {
            store
                .write(|w| {
                    for n in 0..own {
                        w.upsert(key, &ordered_row(&indexes, 100_000 + n, n as f64))?;
                    }
                    Ok(())
                })
                .unwrap();
            let mut reader = cold(&store);
            let found = reader_page(&mut reader, key, &viewer, 50).unwrap();
            let work = reader.take_work();
            eprintln!("{size} own {own} {work:?}");
            assert_eq!(found.len(), own.min(50) as usize);
            assert!(found.iter().all(|r| r.owner == [1; 32]));
            assert!(
                work.rows_read <= own.min(50) + 4
                    && work.pages_read <= 110
                    && work.read_steps < 6000,
                "{work:?}"
            );
            assert_eq!(work.read_sorts, 0);
            store
                .write(|w| {
                    for n in 0..own {
                        w.delete(key, &ordered_row(&indexes, 100_000 + n, n as f64).id)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
    }
}

#[test]
fn a_control_refresh_keeps_the_public_page_at_the_current_head() {
    let mut report = commonfabric_core_store::sequencer::BatchReport::default();
    let mut page = Some(SharedPage {
        key: RelationKey {
            lineage: fixture().header.lineage,
            relation: REL,
        },
        index: Index::Declared(0),
        count: 2,
        generation: report.durable.generation,
        batch: report.durable.batch,
        rows: vec![],
    });
    SharedPage::advance(&mut page, &report);
    assert!(page.is_some());
    report.durable.batch += 2;
    SharedPage::advance(&mut page, &report);
    assert!(page.is_none());
}
