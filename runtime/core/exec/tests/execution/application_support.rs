//! A captured row links to a second row outside the parent window.

use super::*;
use commonfabric_core_exec::{InstalledPlan, Reference, eval::QueryOutput, render::Command};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_store::schema::Value as Stored;
use commonfabric_core_verify::verify_plan_with_imports;

const LINKS: FieldId = FieldId(2);
const ITEMS: RelationId = RelationId(1);
const ITEM: TypeId = TypeId(9);
const LINK: TypeId = TypeId(10);
const INPUT: InputId = InputId(0);
const LIST: QueryId = QueryId(1);
/// The partition of `session(_, _, 0)`.
const OWN: [u8; 1] = [0];

fn key(id: u8) -> RowKey {
    RowKey {
        relation: ITEMS,
        id: Id::from_bytes([id; 32]),
    }
}

fn graph_plan(scope: Scope) -> ExecutablePlan {
    let mut plan = linked_plan();
    let array = plan_type(&mut plan, TypeDef::Array { element: LINK });
    let relation = plan.relations.get_mut(&ITEMS).unwrap();
    relation.scope = scope;
    let mut column = relation.fields[&COUNT].clone();
    column.ty.ty = array;
    column.ty.optional = true;
    let TypeDef::Row { fields } = &mut plan.types[ITEM.0 as usize] else {
        unreachable!()
    };
    fields.insert(LINKS, column.ty.clone());
    relation.fields.insert(LINKS, column);
    plan
}

/// `asks` gives 1 or 2 for whether the field of the target is available, in place
/// of the field.
fn child(scope: Scope, asks: bool) -> ExecutablePlan {
    let mut plan = graph_plan(scope);
    plan.header.lineage = LineageId([2; 32]);
    plan.inputs.insert(
        INPUT,
        InputDef {
            wish: None,
            scope: None,
            ty: LINK,
            kind: InputKind::Reference {
                reads: [KEY, COUNT].into(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    let mut body = PureBody::new(vec![ITEM]);
    let link = body.add(
        LINK,
        Operation::RowGet {
            row: ValueId(0),
            field: COUNT,
        },
    );
    let value = if asks {
        let bool = plan_type(&mut plan, TypeDef::Bool);
        let missing = body.add(
            bool,
            Operation::RowProbe {
                relation: ITEMS,
                row: link,
                field: KEY,
                reason: None,
            },
        );
        let [no, yes] = [1, 2].map(|answer| {
            let constant = plan_constant(&mut plan, INT, Literal::Int { value: answer });
            Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    instructions: vec![instruction(Some(INT), Operation::Constant { constant })],
                    result: Some(INT),
                    exit: Exit::Yield {
                        value: Some(ValueId(0)),
                    },
                },
            })
        });
        let condition = missing;
        body.add(INT, Operation::If { condition, yes, no })
    } else {
        let target = body.add(
            LINK,
            Operation::RowResolve {
                relation: ITEMS,
                row: link,
            },
        );
        body.add(
            INT,
            Operation::RowGet {
                row: target,
                field: KEY,
            },
        )
    };
    let result = body.add(
        ROW,
        Operation::RecordNew {
            fields: vec![RecordEntry {
                field: KEY.0,
                value,
            }],
        },
    );
    let function = body.finish(&mut plan, ROW, result);
    let reads = &mut plan.functions[function.0 as usize].effects.reads;
    reads.relations.insert(ITEMS);
    reads.fields.extend([KEY, COUNT].map(|field| FieldUse {
        relation: ITEMS,
        field,
    }));
    let query = plan.queries.get_mut(&LIST).unwrap();
    query.parameters.push(Parameter {
        id: ParameterId(0),
        ty: LINK,
        source: ParameterSource::Input { input: INPUT },
    });
    query.inputs.insert(ViewInput::Binding { input: INPUT });
    query.nodes[0].operator = Operator::PointRead {
        relation: ITEMS,
        reference: QueryArgument::Parameter { id: ParameterId(0) },
    };
    query.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Map {
            from: edge(0, ITEM),
            function,
            sub_key: None,
        },
    });
    query.output = edge(1, ROW);
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.row_type = ROW;
    view.inputs = query.inputs.clone();
    plan
}

struct Fixture {
    parent: ExecutablePlan,
    child: InstalledPlan,
    labels: LabelDictionary,
    world: World,
    window: QueryOutput,
}

impl Fixture {
    fn new() -> Self {
        Self::scoped(Scope::PerSpace)
    }

    fn scoped(scope: Scope) -> Self {
        Self::with(child(scope, false), scope)
    }

    fn with(child: ExecutablePlan, scope: Scope) -> Self {
        let hash = executable_hash(&child).unwrap();
        let child = InstalledPlan::from_executable(child, hash).unwrap();
        let mut parent = graph_plan(scope);
        let sub_plan = SubPlanUseId(0);
        parent.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                site: SiteId([5; 32]),
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::PerRow { query: LIST },
                bindings: [(INPUT, Binding::Column { field: COUNT })].into(),
            },
        );
        let TemplateNode::Element { children, .. } =
            &mut parent.templates.get_mut(&TemplateId(0)).unwrap().root
        else {
            unreachable!()
        };
        children.push(TemplateNode::Application {
            sub_plan,
            bindings: Default::default(),
        });
        let verified = verify_plan_with_imports(&parent, &[&child]).unwrap();
        let mut labels = LabelDictionary::new();
        let mut target = linked(3, 2);
        target.row.fields.insert(KEY.0, Stored::Int(93));
        let mut world = materialize(
            &Default::default(),
            &parent,
            [linked(1, 2), linked(2, 3), target],
            &mut labels,
            &Default::default(),
        )
        .unwrap();
        if scope != Scope::PerSpace {
            for id in 1..=3 {
                world.partitions.insert(key(id), OWN.into());
            }
        }
        let mut window = Evaluator::new(
            &verified,
            &world,
            &session(&labels, "reader", 0),
            &SpaceIdentity::new(&[6; 32]),
            &Default::default(),
            &Default::default(),
        )
        .query(LIST, &[], &mut labels, 65536, &mut Default::default())
        .unwrap();
        window.rows.truncate(1);
        assert_eq!(window.rows[0].id, key(1).id);
        Self {
            parent,
            child,
            labels,
            world,
            window,
        }
    }

    fn pack(&mut self, viewer: &str, display: &str) -> Result<views::Output, Refusal> {
        let verified = verify_plan_with_imports(&self.parent, &[&self.child]).unwrap();
        views::pack(
            &Evaluator::new(
                &verified,
                &self.world,
                &session(&self.labels, viewer, 0),
                &SpaceIdentity::new(&[6; 32]),
                &Default::default(),
                &Default::default(),
            ),
            session(&self.labels, display, 0).clearance(),
            VIEW,
            &self.window,
            &mut self.labels,
        )
    }

    /// Asks for some fields of the last row by name.
    fn named(
        &mut self,
        viewer: &str,
        display: &str,
        field: FieldId,
    ) -> Result<views::Row, Refusal> {
        let verified = verify_plan_with_imports(&self.parent, &[&self.child]).unwrap();
        views::pack_reference(
            &Evaluator::new(
                &verified,
                &self.world,
                &session(&self.labels, viewer, 0),
                &SpaceIdentity::new(&[6; 32]),
                &Default::default(),
                &Default::default(),
            ),
            session(&self.labels, display, 0).clearance(),
            &key(3),
            &mut self.labels,
            &[item(field)].into(),
        )
    }
}

fn item(field: FieldId) -> FieldUse {
    FieldUse {
        relation: ITEMS,
        field,
    }
}

#[test]
fn child_resolves_the_second_hop_without_extending_the_parent_window() {
    let mut f = Fixture::new();
    let packed = f.pack("reader", "reader").unwrap();
    assert_eq!(packed.rows.len(), 1);
    assert_eq!(packed.rows[0].id, key(1).id);
    let image = [((VIEW, 0), packed)].into();
    let delivered = views::restore(&f.parent, &image, &mut f.labels).unwrap();
    assert_eq!(delivered[&(LIST, 0)].as_ref().unwrap().rows.len(), 1);
    let mut first = baseline(&f.parent);
    first.rows.clear();
    first.plans.push(PlanBytes {
        hash: f.child.verified().hash(),
        bytes: encode_executable(f.child.verified().executable()).unwrap(),
    });
    let mut core = BrowserCore::default();
    core.first_with_views(
        first,
        vec![],
        vec![],
        views::diff(&Default::default(), &image),
    )
    .unwrap();
    let batch = core.tick_composed(0.).unwrap();
    hole(&batch.roots, 7);
    assert!(batch.children.iter().any(|c| matches!(
        c, Command::Render(Change::SetHole { value, .. }) if *value.value == Value::Int(93)
    )));
}

/// A row that lacks a value which the plan requires. A save can have removed
/// the field while an instance on the earlier plan still shows it.
#[test]
fn a_row_without_a_required_value_reaches_a_child() {
    let mut f = Fixture::new();
    f.world
        .rows
        .get_mut(&key(3))
        .unwrap()
        .fields
        .remove(&KEY)
        .unwrap();
    let packed = f.pack("reader", "reader").unwrap();
    let fields = &packed.support[&key(3)].fields;
    assert_eq!(fields[&KEY.0].reason, Some(UnavailableReason::Error));
    assert_eq!(fields[&COUNT.0].reason, None);
    let image = [((VIEW, 0), packed)].into();
    let mut first = baseline(&f.parent);
    first.rows.clear();
    first.plans.push(PlanBytes {
        hash: f.child.verified().hash(),
        bytes: encode_executable(f.child.verified().executable()).unwrap(),
    });
    let mut core = BrowserCore::default();
    let views = views::diff(&Default::default(), &image);
    core.first_with_views(first, vec![], vec![], views).unwrap();
    let batch = core.tick_composed(0.).unwrap();
    hole(&batch.roots, 7);
}

#[test]
fn a_cycle_and_repeated_roots_deliver_each_target_once() {
    let mut f = Fixture::new();
    let mut second = f.window.rows[0].clone();
    second.id = key(4).id;
    f.window.rows.push(second);
    let packed = f.pack("reader", "reader").unwrap();
    assert_eq!(
        packed.support.keys().cloned().collect::<Vec<_>>(),
        [key(2), key(3)]
    );
    assert_eq!(f.pack("reader", "reader").unwrap(), packed);
}

/// The label of the row itself decides whether it is there.
#[test]
fn either_clearance_can_withhold_a_row_and_its_descendants_like_an_absent_target() {
    let mut f = Fixture::new();
    let private = private();
    let label = f.labels.intern(private.clone()).unwrap();
    let mut target = f.world.rows.remove(&key(3)).unwrap();
    let absent = f.pack("reader", "reader").unwrap();
    assert_eq!(absent.support.len(), 1);
    target.fields.insert(COUNT, link(1, f.labels.public()));
    target.existence = label;
    f.world.rows.insert(key(3), target);
    assert_eq!(f.pack("reader", "other").unwrap(), absent);
    assert_eq!(f.pack("other", "reader").unwrap(), absent);
    let allowed = f.pack("reader", "reader").unwrap();
    assert!(allowed.support.contains_key(&key(1)));
    assert_eq!(allowed.support[&key(3)].label, private);
}

fn private() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        integrity: vec![],
    }
}

fn link(id: u8, label: commonfabric_core_kernel::TimedLabel) -> Datum {
    Datum::new(Value::Reference(Reference::Row(key(id))), label)
}

/// The rest of the row arrives, and what it links to. In the place of the field is
/// the same reason whatever the value is. A value that the row lacks has another.
#[test]
fn either_clearance_can_withhold_a_field_alone() {
    let mut f = Fixture::new();
    let label = f.labels.intern(private()).unwrap();
    let public = f.labels.public();
    let target = f.world.rows.get_mut(&key(3)).unwrap();
    target.fields.insert(COUNT, link(1, public));
    let mut packed = vec![];
    for value in [93, 94] {
        let value = Datum::new(Value::Int(value), label.clone());
        let target = f.world.rows.get_mut(&key(3)).unwrap();
        target.fields.insert(KEY, value);
        let allowed = f.pack("reader", "reader").unwrap();
        assert_eq!(allowed.support[&key(3)].fields[&KEY.0].reason, None);
        assert_eq!(allowed.support[&key(3)].fields[&KEY.0].labels, [private()]);
        for (viewer, display) in [("reader", "other"), ("other", "reader")] {
            packed.push(f.pack(viewer, display).unwrap());
        }
    }
    let target = f.world.rows.get_mut(&key(3)).unwrap();
    target.fields.remove(&KEY).unwrap();
    let lacking = f.pack("reader", "reader").unwrap();
    assert!(lacking.support.contains_key(&key(1)));
    let field = &lacking.support[&key(3)].fields[&KEY.0];
    assert_eq!(field.reason, Some(UnavailableReason::Error));
    assert_eq!(field.value, None);
    for (n, mut output) in packed.into_iter().enumerate() {
        let fields = &mut output.support.get_mut(&key(3)).unwrap().fields;
        let withheld = fields.insert(KEY.0, field.clone()).unwrap();
        assert_eq!(withheld.reason, Some(UnavailableReason::Refused));
        assert_eq!(withheld.value, None);
        // Only the person who was refused may read the reason (VIEW-83).
        let viewer = if n % 2 == 0 { "reader" } else { "other" };
        let reader = Atom::User(viewer.into());
        assert_eq!(withheld.labels[0].confidentiality, [[reader]]);
        assert_eq!(output, lacking);
    }
}

/// A child can ask whether the field is there. One that did not arrive is not, for
/// either reason that the row came without it.
#[test]
fn a_child_does_not_take_a_field_that_did_not_arrive_for_an_available_one() {
    for (withheld, lacking) in [(false, false), (true, false), (false, true)] {
        let mut f = Fixture::with(child(Scope::PerSpace, true), Scope::PerSpace);
        let label = f.labels.intern(private()).unwrap();
        let target = f.world.rows.get_mut(&key(3)).unwrap();
        if withheld {
            target.fields.get_mut(&KEY).unwrap().label = label;
        } else if lacking {
            target.fields.remove(&KEY).unwrap();
        }
        let image = [((VIEW, 0), f.pack("other", "other").unwrap())].into();
        let mut first = baseline(&f.parent);
        first.session.principal = "other".into();
        first.rows.clear();
        first.plans.push(PlanBytes {
            hash: f.child.verified().hash(),
            bytes: encode_executable(f.child.verified().executable()).unwrap(),
        });
        let mut core = BrowserCore::default();
        let views = views::diff(&Default::default(), &image);
        core.first_with_views(first, vec![], vec![], views).unwrap();
        let batch = core.tick_composed(0.).unwrap();
        let expected = if withheld || lacking { 2 } else { 1 };
        assert!(
            batch.children.iter().any(|c| matches!(
                c, Command::Render(Change::SetHole { value, .. })
                    if *value.value == Value::Int(expected)
            )),
            "{withheld} {lacking} {:?}",
            batch.children
        );
    }
}

/// Who asks for a field by name gets it or the reason that it is refused.
#[test]
fn a_field_asked_for_by_name_is_refused_to_who_may_not_read_it() {
    let mut f = Fixture::new();
    let label = f.labels.intern(private()).unwrap();
    let target = f.world.rows.get_mut(&key(3)).unwrap();
    target.fields.get_mut(&KEY).unwrap().label = label;
    for (viewer, display) in [("reader", "other"), ("other", "reader")] {
        let row = f.named(viewer, display, KEY).unwrap();
        assert_eq!(row.fields[&KEY.0].reason, Some(UnavailableReason::Refused));
        assert_eq!(row.fields[&KEY.0].value, None);
        let row = f.named(viewer, display, COUNT).unwrap();
        assert_eq!(row.fields.keys().copied().collect::<Vec<_>>(), [COUNT.0]);
    }
    let row = f.named("reader", "reader", KEY).unwrap();
    assert_eq!(row.fields[&KEY.0].value, Some(Stored::Int(93)));
}

/// A field that each person has for themselves is loaded by itself. Until then
/// nobody knows whether it has a value.
#[test]
fn a_field_of_a_person_that_is_not_loaded_is_not_absent() {
    let mut f = Fixture::new();
    let field = item(LINKS);
    f.parent
        .interface
        .field_scopes
        .insert(field.clone(), Scope::PerUser);
    for (loaded, reason) in [(false, Some(UnavailableReason::Error)), (true, None)] {
        if loaded {
            f.world.scoped_fields.insert(field.clone());
        }
        let packed = f.pack("reader", "reader").unwrap();
        let fields = &packed.support[&key(3)].fields;
        assert_eq!(fields[&LINKS.0].reason, reason);
        assert_eq!(fields[&KEY.0].reason, None);
        assert_eq!(f.named("reader", "reader", LINKS).is_ok(), loaded);
    }
}

/// A withheld link says nothing of its target. An optional value that is
/// withheld does not read as one that is absent.
#[test]
fn a_withheld_field_names_no_row_and_is_not_absent() {
    let mut f = Fixture::new();
    let label = f.labels.intern(private()).unwrap();
    let list = |f: &Fixture, id| Value::Array(vec![link(id, f.labels.public())]);
    let absent = f.pack("other", "other").unwrap();
    assert_eq!(absent.support[&key(3)].fields[&LINKS.0].reason, None);
    let mut packed = vec![];
    for id in [1, 4] {
        let fields = [
            (COUNT, link(id, label.clone())),
            (LINKS, Datum::new(list(&f, id), label.clone())),
        ];
        let target = f.world.rows.get_mut(&key(3)).unwrap();
        target.fields.extend(fields);
        packed.push(f.pack("other", "other").unwrap());
        let allowed = f.pack("reader", "reader").unwrap();
        assert_eq!(allowed.support.contains_key(&key(1)), id == 1);
    }
    assert_eq!(packed[0], packed[1]);
    assert!(!packed[0].support.contains_key(&key(1)));
    for field in [COUNT, LINKS] {
        let field = &packed[0].support[&key(3)].fields[&field.0];
        assert_eq!(field.reason, Some(UnavailableReason::Refused));
        assert_eq!(field.value, None);
        assert!(field.references.is_empty());
    }
}

/// A row of another person is left out as if it were not there, even if a row of
/// this person names it.
#[test]
fn only_a_row_of_the_own_partition_is_delivered() {
    let mut f = Fixture::scoped(Scope::PerUser);
    let all = f.pack("reader", "reader").unwrap();
    assert_eq!(all.support.len(), 2);
    let target = f.world.rows.remove(&key(3)).unwrap();
    let absent = f.pack("reader", "reader").unwrap();
    assert!(absent.support.contains_key(&key(2)));
    assert_eq!(absent.support.len(), 1);
    f.world.rows.insert(key(3), target);
    for other in [Some(vec![1]), None] {
        f.world.partitions.remove(&key(3));
        if let Some(other) = other {
            f.world.partitions.insert(key(3), other);
        }
        assert_eq!(f.pack("reader", "reader").unwrap(), absent);
    }
}

#[test]
fn membership_ceiling_applies_before_lookup_even_for_a_public_row() {
    let mut f = Fixture::new();
    let relation = RelationId(2);
    f.parent
        .relations
        .insert(relation, f.parent.relations[&ITEMS].clone());
    let mut other = linked(3, 2);
    other.relation = relation;
    f.world = materialize(
        &Default::default(),
        &f.parent,
        [linked(2, 3), other],
        &mut f.labels,
        &Default::default(),
    )
    .unwrap();
    let private = Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        integrity: vec![],
    };
    f.world
        .existence_ceilings
        .insert(relation, f.labels.intern(private.clone()).unwrap());
    let target = RowKey { relation, ..key(3) };
    assert_eq!(
        f.pack("reader", "reader").unwrap().support[&target].label,
        private
    );
    let denied = f.pack("other", "other").unwrap();
    assert_eq!(denied.support.len(), 1);
    f.world.rows.remove(&target).unwrap();
    assert_eq!(f.pack("other", "other").unwrap(), denied);
}

#[test]
fn expiry_removes_only_support_after_the_deadline() {
    let mut f = Fixture::new();
    let before = f.pack("reader", "reader").unwrap();
    let mut target = linked(3, 2);
    target.row.expiry = Some(10);
    f.world = materialize(
        &BrowserPolicy {
            time: 11,
            ..Default::default()
        },
        &f.parent,
        [linked(2, 3), target],
        &mut f.labels,
        &Default::default(),
    )
    .unwrap();
    let after = f.pack("reader", "reader").unwrap();
    assert_eq!(after.rows, before.rows);
    assert_eq!(after.support.len(), 1);
    let changes = views::diff(&[((VIEW, 0), before)].into(), &[((VIEW, 0), after)].into());
    assert!(matches!(
        changes[&(VIEW, 0)].as_slice(),
        [views::Edit::Update { support: Some(ITEMS), id, label: None, .. }] if *id == key(3).id
    ));
}

#[test]
fn chains_stop_at_the_depth_limit_and_back_edges_cost_no_extra_hop() {
    use commonfabric_core_oplib::collections::MAX_DEPTH;
    let mut f = Fixture::new();
    let last = MAX_DEPTH as u8 + 1;
    f.world = materialize(
        &Default::default(),
        &f.parent,
        (2..last)
            .map(|id| linked(id, id + 1))
            .chain([linked(last, 2)]),
        &mut f.labels,
        &Default::default(),
    )
    .unwrap();
    assert_eq!(f.pack("reader", "reader").unwrap().support.len(), MAX_DEPTH);
    f.world.rows.get_mut(&key(last)).unwrap().fields.insert(
        COUNT,
        Datum::new(
            Value::Reference(Reference::Row(key(last + 1))),
            f.labels.public(),
        ),
    );
    assert_eq!(f.pack("reader", "reader"), Err(Refusal::Limit));
}

#[test]
fn nested_links_share_one_budget_including_distinct_missing_targets() {
    use commonfabric_core_oplib::collections::MAX_ELEMENTS;
    let mut f = Fixture::new();
    let link = |key| Datum::new(Value::Reference(Reference::Row(key)), f.labels.public());
    let mut children = vec![link(key(1)), link(key(1))];
    for i in 0..MAX_ELEMENTS - 3 {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&(i as u64).to_le_bytes());
        children.push(link(RowKey {
            relation: ITEMS,
            id: Id::from_bytes(bytes),
        }));
    }
    f.world.rows.get_mut(&key(2)).unwrap().fields.insert(
        LINKS,
        Datum::new(Value::Array(children.clone()), f.labels.public()),
    );
    let packed = f.pack("reader", "reader").unwrap();
    assert_eq!(packed.support.len(), 3);
    assert!(packed.support.contains_key(&key(1)));
    children.push(Datum::new(
        Value::Reference(Reference::Row(key(4))),
        f.labels.public(),
    ));
    f.world
        .rows
        .get_mut(&key(2))
        .unwrap()
        .fields
        .insert(LINKS, Datum::new(Value::Array(children), f.labels.public()));
    assert_eq!(f.pack("reader", "reader"), Err(Refusal::Limit));
}

/// A field is withheld as a whole for the label of one of its parts.
#[test]
fn a_nested_label_withholds_the_field_and_traversal_stops_there() {
    let mut f = Fixture::new();
    let label = f.labels.intern(private()).unwrap();
    let mut packed = vec![];
    for id in [1, 4] {
        let list = Value::Array(vec![link(id, label.clone())]);
        let list = Datum::new(list, f.labels.public());
        let target = f.world.rows.get_mut(&key(3)).unwrap();
        target.fields.insert(LINKS, list);
        packed.push(f.pack("reader", "other").unwrap());
        let allowed = f.pack("reader", "reader").unwrap();
        assert_eq!(
            allowed.support[&key(3)].fields[&LINKS.0].labels,
            [Label::default(), private()]
        );
        assert_eq!(allowed.support.contains_key(&key(1)), id == 1);
    }
    assert_eq!(packed[0], packed[1]);
    assert!(!packed[0].support.contains_key(&key(1)));
    let fields = &packed[0].support[&key(3)].fields;
    assert_eq!(fields[&LINKS.0].reason, Some(UnavailableReason::Refused));
    assert!(fields[&LINKS.0].references.is_empty());
    assert_eq!(fields[&KEY.0].reason, None);
}

#[test]
fn references_in_uncaptured_columns_do_not_start_a_traversal() {
    let mut f = Fixture::new();
    let row = &mut f.window.rows[0];
    let mut fields = row.fields().unwrap().clone();
    let link = Datum::new(Value::Reference(Reference::Row(key(1))), f.labels.public());
    fields.insert(
        LINKS.0,
        Datum::new(Value::Array(vec![link]), f.labels.public()),
    );
    row.record = Datum::new(Value::Record(fields), row.record.label.clone());
    let packed = f.pack("reader", "reader").unwrap();
    assert_eq!(packed.support.len(), 2);
    assert!(!packed.support.contains_key(&key(1)));
}

/// Paints a parent whose child has a child of its own with a computed input.
fn nested_computed_capture(fails: bool, scope: Scope) -> Vec<Command> {
    let mut f = Fixture::scoped(scope);
    let leaf = f.child.verified();
    let mut middle = child(scope, false);
    middle.header.lineage = LineageId([3; 32]);
    let optional = plan_type(&mut middle, TypeDef::Optional { value: LINK });
    let projection = plan_type(
        &mut middle,
        TypeDef::Row {
            fields: [
                (
                    KEY,
                    FieldType {
                        optional: true,
                        ..field(LINK)
                    },
                ),
                (COUNT, field(LINK)),
            ]
            .into(),
        },
    );
    let mut body = PureBody::new(vec![ITEM]);
    let link = body.add(
        LINK,
        Operation::RowGet {
            row: ValueId(0),
            field: COUNT,
        },
    );
    let wrapped = body.add(optional, Operation::OptionalSome { value: link });
    let output = body.add(
        projection,
        Operation::RecordNew {
            fields: vec![
                RecordEntry {
                    field: KEY.0,
                    value: wrapped,
                },
                RecordEntry {
                    field: COUNT.0,
                    value: link,
                },
            ],
        },
    );
    let map = body.finish(&mut middle, projection, output);
    let reads = &mut middle.functions[map.0 as usize].effects.reads;
    reads.relations.insert(ITEMS);
    reads.fields.insert(FieldUse {
        relation: ITEMS,
        field: COUNT,
    });
    let query = middle.queries.get_mut(&LIST).unwrap();
    query.nodes[1] = QueryNode {
        row_type: projection,
        operator: Operator::Map {
            from: edge(0, ITEM),
            function: map,
            sub_key: None,
        },
    };
    query.output = edge(1, projection);
    middle.views.get_mut(&VIEW).unwrap().row_type = projection;
    let mut capture = PureBody::new(vec![projection]);
    let link = capture.add(
        LINK,
        Operation::RowGet {
            row: ValueId(0),
            field: COUNT,
        },
    );
    let function = if fails {
        let text = plan_type(&mut middle, TypeDef::String);
        let constant = ConstantId(middle.constants.len() as u32);
        let value = "no input".into();
        let value = Literal::String { value };
        middle.constants.push(Constant::Value { ty: text, value });
        let reason = capture.add(text, Operation::Constant { constant });
        let function = capture.finish(&mut middle, LINK, link);
        middle.functions[function.0 as usize].body.exit = Exit::Fault { reason };
        function
    } else {
        capture.finish(&mut middle, LINK, link)
    };
    let sub_plan = SubPlanUseId(0);
    middle.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            target: SubPlanTarget::Plan { hash: leaf.hash() },
            mode: SubPlanMode::PerRow { query: LIST },
            site: SiteId([7; 32]),
            bindings: [(INPUT, Binding::Compute { function })].into(),
        },
    );
    let template = middle.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.clear();
    middle.handlers.get_mut(&HANDLER).unwrap().bound = false;
    template.root = TemplateNode::Application {
        sub_plan,
        bindings: Default::default(),
    };
    verify_plan_with_imports(&middle, &[&f.child]).unwrap();
    f.parent.sub_plans.get_mut(&sub_plan).unwrap().target = SubPlanTarget::Plan {
        hash: executable_hash(&middle).unwrap(),
    };
    let mut first = baseline(&f.parent);
    first.rows = vec![linked(1, 2), linked(2, 3), linked(3, 4), linked(4, 1)];
    first.rows[3].row.fields.insert(KEY.0, Stored::Int(81));
    for plan in [&middle, leaf.executable()] {
        first.plans.push(PlanBytes {
            hash: executable_hash(plan).unwrap(),
            bytes: encode_executable(plan).unwrap(),
        });
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let children = core.tick_composed(0.).unwrap().children;
    assert!(core.tick_composed(1.).unwrap().children.is_empty());
    children
}

#[test]
fn nested_computed_capture_accepts_a_present_optional_reference_in_a_local_row() {
    for scope in [Scope::PerSpace, Scope::PerUser, Scope::PerSession] {
        let children = nested_computed_capture(false, scope);
        let mut mounts = children.iter().filter_map(|c| match c {
            Command::MountSlot {
                instance, parent, ..
            } => Some((*instance, &parent.instance)),
            _ => None,
        });
        let (outer, _) = mounts.next().unwrap();
        let (inner, parent) = mounts.next().unwrap();
        assert_eq!(*parent, InstanceRef::Explicit(outer));
        assert!(children.iter().any(|c| matches!(c,Command::Render(Change::SetHole{instance,value,..}) if *instance==InstanceRef::Explicit(inner) && *value.value==Value::Int(81))));
    }
}

/// The position of a child whose input failed stays empty, without a text
/// and without an effect on the child around it.
#[test]
fn a_child_whose_computed_input_fails_is_not_mounted() {
    let children = nested_computed_capture(true, Scope::PerSpace);
    let mounts = children
        .iter()
        .filter(|command| matches!(command, Command::MountSlot { .. }));
    let working = nested_computed_capture(false, Scope::PerSpace);
    let working = working
        .iter()
        .filter(|command| matches!(command, Command::MountSlot { .. }));
    assert_eq!(mounts.count() * 2, working.count());
    let failed = |command: &Command| matches!(command, Command::Minimum { .. });
    assert!(!children.iter().any(failed), "{children:?}");
}
