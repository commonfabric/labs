//! Search operator adapters for the deterministic operation library.

use commonfabric_core_oplib::{Fault, search, vector};

use super::*;
use crate::runtime::numeric;

pub(super) fn index<'a>(
    query: &QueryDef,
    from: &QueryEdge,
    index: SearchIndexId,
    plan: &'a ExecutablePlan,
) -> Result<&'a IndexDef, Refusal> {
    let Operator::Scan { relation } = query.nodes[from.node.0 as usize].operator else {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        });
    };
    plan.relations[&relation]
        .indexes
        .get(&index)
        .ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        })
}

pub(super) fn fault(error: Fault) -> Refusal {
    match error {
        Fault::Fuel => Refusal::Limit,
        _ => Refusal::InvalidInput,
    }
}

impl Read<'_, '_> {
    /// Gathers the index branches in declaration order and evaluates their shared ranker.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn indexed_search(
        &mut self,
        query: &QueryDef,
        graph: &[Rows],
        params: &Params<'_>,
        sources: &[IndexedSearchSource],
        target: &QueryArgument,
        function: FunctionId,
    ) -> Result<Rows, Refusal> {
        let target = self.argument(target, params)?;
        self.observe(&target.label)?;
        if *target.value == Value::Undefined {
            return Ok(Vec::new());
        }
        let mut selected = Vec::new();
        let mut keys = Vec::new();
        let mut origins = Vec::new();
        let mut direction = Direction::Ascending;
        for (branch, source) in sources.iter().enumerate() {
            let IndexDef::Search {
                key,
                filter,
                parts,
                spec,
                ..
            } = index(query, &source.from, source.index, self.evaluator.plan())?
            else {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            };
            if matches!(spec, SearchSpec::Text { .. }) {
                direction = Direction::Descending;
            }
            let branch = ordinal(branch);
            self.charge(parts.len())?;
            let parts = try_map(parts.iter().zip(&source.parts), |(&key, argument)| {
                self.argument(argument, params).map(|value| (key, value))
            })?;
            for row in &graph[source.from.node.0 as usize] {
                self.charge(1)?;
                if let Some(filter) = filter
                    && !self.predicate(*filter, row)?
                {
                    continue;
                }
                if !self.matches_parts(row, &parts)? {
                    continue;
                }
                if origins.len() == MAX_ELEMENTS {
                    return Err(self.bound(super::Limit::Elements, MAX_ELEMENTS as u64));
                }
                let order = ascending(branch.clone(), row.order.clone());
                origins.push((row.id, order));
                keys.push(self.unary(*key, &row.record)?);
                selected.push(match source.project {
                    Some(project) => self.unary(project, &row.record)?,
                    None => row.record.clone(),
                });
            }
        }
        let label = self.observation.clone();
        let result = self.function(
            function,
            vec![
                Datum::new(Value::Array(selected), label.clone()),
                Datum::new(Value::Array(keys), label),
                target,
            ],
        )?;
        self.ranked_search_rows(&result, &origins, &direction)
    }

    pub(super) fn matches_parts(
        &mut self,
        row: &OutputRow,
        parts: &[(FunctionId, Datum)],
    ) -> Result<bool, Refusal> {
        for (key, expected) in parts {
            let actual = self.unary(*key, &row.record)?;
            self.observe(&actual.label)?;
            self.observe(&expected.label)?;
            if !order::values(&actual.value, &expected.value, &mut self.fuel)?.is_eq()
                || matches!(*actual.value, Value::Number(n) if f64::from_bits(n.bits()).is_nan())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Evaluates the ranker over the authorized upstream result.
    pub(super) fn recomputed_search(
        &mut self,
        graph: &[Rows],
        params: &Params<'_>,
        from: &QueryEdge,
        target: &QueryArgument,
        function: FunctionId,
        direction: &Direction,
    ) -> Result<Rows, Refusal> {
        let target = self.argument(target, params)?;
        self.observe(&target.label)?;
        if *target.value == Value::Undefined {
            return Ok(Vec::new());
        }
        let (mut args, inputs) = self.query_arrays(function, std::slice::from_ref(from), graph)?;
        args.push(target);
        let (result, _) = self.call_observed(function, args, &[], inputs)?;
        let origins = crate::map_vec(&graph[from.node.0 as usize], |row| {
            (row.id, row.order.clone())
        });
        self.ranked_search_rows(&result, &origins, direction)
    }

    /// Keeps the ranker's hit order and attaches an order key for downstream windows.
    fn ranked_search_rows(
        &mut self,
        result: &Datum,
        origins: &[(Id, Rc<QueryOrder>)],
        direction: &Direction,
    ) -> Result<Rows, Refusal> {
        let hits = self.array_items(result)?;
        let mut seen = vec![false; origins.len()];
        let mut output = Vec::with_capacity(hits.len());
        for hit in hits {
            self.observe(&hit.label)?;
            let fields = record(hit)?;
            let position = fields.get(&0).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
            self.observe(&position.label)?;
            let Value::Int(position) = *position.value else {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            };
            let position = usize::try_from(position).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
            let (id, input_order) = origins.get(position).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
            if std::mem::replace(&mut seen[position], true) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            }
            let record = fields
                .get(&1)
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?
                .clone();
            let score = fields
                .get(&2)
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?
                .clone();
            self.value(&score)?;
            let order = tuple(
                vec![
                    Rc::new(QueryOrder::Field {
                        value: score,
                        direction: direction.clone(),
                    }),
                    input_order.clone(),
                    Rc::new(QueryOrder::Identity(*id)),
                ],
                Direction::Ascending,
            );
            output.push(OutputRow {
                id: *id,
                record,
                order,
            });
        }
        Ok(output)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn text_search(
        &mut self,
        rows: &[OutputRow],
        index: &IndexDef,
        text: &Datum,
        mode: &TextMatch,
        prefix: bool,
    ) -> Result<Rows, Refusal> {
        let IndexDef::Text { fields, filter, .. } = index else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        self.value(text)?;
        let Value::Text(text) = &*text.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let mut readable_rows = Vec::new();
        let mut documents = Vec::new();
        for row in rows {
            if let Some(filter) = filter
                && !self.predicate(*filter, row)?
            {
                continue;
            }
            // Confirmed-window clients still check the predicate, visibility
            // and field types before the scan is refused.
            let mut document = search::scan_buffer(fields.len());
            for field in fields {
                let value = row.field(field.column)?;
                self.value(value)?;
                match &*value.value {
                    Value::Text(text) if search::LOCAL_SCAN => document.push(text.clone()),
                    Value::Undefined if search::LOCAL_SCAN => document.push(Text::from_utf16(&[])),
                    Value::Text(_) | Value::Undefined => {}
                    _ => {
                        return Err({
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::InvalidInput
                        });
                    }
                }
            }
            if search::LOCAL_SCAN {
                documents.push(document);
                readable_rows.push(row);
            }
        }
        let options = search::Options {
            weights: search::LOCAL_SCAN
                .then(|| crate::map_vec(fields, |field| f64::from_bits(field.weight.bits()))),
            any: *mode == TextMatch::Any,
            prefix,
        };
        let hits =
            search::search_text(&documents, text, &options, &mut self.fuel).map_err(fault)?;
        Ok(crate::map_vec(
            hits.into_iter().enumerate(),
            |(index, hit)| OutputRow {
                order: Rc::new(QueryOrder::Ordinal(index as u64)),
                ..readable_rows[hit.position].clone()
            },
        ))
    }

    /// Ranks a materialized scan. Its downstream window can resume even
    /// when changes ahead of the anchor shift every ordinal (SEARCH-4).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn nearest(
        &mut self,
        rows: &[OutputRow],
        index: &IndexDef,
        target: &Datum,
    ) -> Result<Rows, Refusal> {
        let IndexDef::Vector {
            key,
            metric,
            filter,
            ..
        } = index
        else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        self.value(target)?;
        if *target.value == Value::Undefined {
            return Ok(Vec::new());
        }
        let Value::Vector { origin, components } = &*target.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let goal = numeric::vector(origin, components, &mut self.fuel).map_err(fault)?;
        let metric = numeric::metric(metric);
        if !goal.searchable(metric) {
            return Ok(Vec::new());
        }
        let prepared = vector::Prepared::new(&goal, metric, &mut self.fuel).map_err(fault)?;
        let mut matches = Vec::new();
        for (ordinal, row) in rows.iter().enumerate() {
            if let Some(filter) = filter
                && !self.predicate(*filter, row)?
            {
                continue;
            }
            let value = row.field(*key)?;
            self.value(value)?;
            if let Value::Vector {
                origin: source,
                components,
            } = &*value.value
                && source == origin
                && let Some(distance) = prepared
                    .distance(
                        goal.source(),
                        components.iter().map(|c| f32::from_bits(c.bits())),
                        &mut self.fuel,
                    )
                    .map_err(fault)?
            {
                let label = cfc::join(self.labels, &value.label, &target.label)?;
                matches.push((distance, ordinal, row, label));
            }
        }
        if !matches.is_empty() {
            self.charge(
                matches
                    .len()
                    .saturating_mul(matches.len().ilog2() as usize + 1),
            )?;
        }
        stable_sort_by(&mut matches, |a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.id.cmp(&b.2.id))
        });
        Ok(crate::map_vec(matches, |(distance, _, row, label)| {
            OutputRow {
                order: tuple(
                    vec![
                        Rc::new(QueryOrder::Field {
                            value: Datum::new(Value::Number(Number::new(distance)), label),
                            direction: Direction::Ascending,
                        }),
                        row.order.clone(),
                        Rc::new(QueryOrder::Identity(row.id)),
                    ],
                    Direction::Ascending,
                ),
                ..row.clone()
            }
        }))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{Row, World};
    use commonfabric_core_ir::identity::SpaceIdentity;
    use commonfabric_core_kernel::{Clearance, MemoPosition, make_principal};
    use commonfabric_core_store::vectors as v;
    use commonfabric_core_verify::verify_plan;

    const REL: RelationId = RelationId(0);
    const QUERY: QueryId = QueryId(0);
    const KEY: FieldId = FieldId(0);

    fn nearest_plan() -> ExecutablePlan {
        let row_type = TypeId(1);
        let field = FieldType {
            ty: TypeId(0),
            optional: false,
            requires_integrity: None,
        };
        let site = SearchIndexId(0);
        let source = ViewInput::Relation { relation: REL };
        let edge = |i| QueryEdge {
            node: NodeId(i),
            row_type,
        };
        let relation = RelationDef {
            row_type,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: [(
                KEY,
                FieldDef {
                    ty: field.clone(),
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )]
            .into(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: [(
                site,
                IndexDef::Vector {
                    site: SiteId([42; 32]),
                    key: KEY,
                    metric: Metric::Euclidean,
                    filter: None,
                },
            )]
            .into(),
            source: RelationSource::Stored,
        };
        let query = QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type,
                    operator: Operator::Nearest {
                        from: edge(0),
                        index: site,
                        target: QueryArgument::Constant { id: ConstantId(0) },
                    },
                },
                QueryNode {
                    row_type,
                    operator: Operator::Window {
                        from: edge(1),
                        spec: Window {
                            order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                                .into_iter()
                                .map(|column| OrderKey {
                                    column,
                                    direction: Direction::Ascending,
                                })
                                .collect(),
                            anchor: WindowAnchor::Start,
                            direction: Direction::Ascending,
                            offset: None,
                            count: QueryArgument::Constant { id: ConstantId(1) },
                        },
                    },
                },
            ],
            output: edge(2),
            viewer_dependent: false,
            inputs: [source.clone()].into(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        };
        let view = ViewDef {
            query: QUERY,
            row_type,
            demand: Demand::Maintained,
            inputs: [source].into(),
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        };
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE,
                lineage: LineageId([1; 32]),
            },
            types: vec![
                TypeDef::Vector {
                    source: VectorSource::Numbers,
                },
                TypeDef::Row {
                    fields: [(KEY, field)].into(),
                },
                TypeDef::Int,
            ],
            relations: [(REL, relation)].into(),
            queries: [(QUERY, query)].into(),
            views: [(ViewId(0), view)].into(),
            constants: vec![
                Constant::Value {
                    ty: TypeId(0),
                    value: Literal::Vector {
                        origin: VectorOrigin::Numbers,
                        components: vec![Component::new(0.).unwrap()],
                    },
                },
                Constant::Value {
                    ty: TypeId(2),
                    value: Literal::Int { value: 3 },
                },
            ],
            inputs: BTreeMap::new(),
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

    #[test]
    fn maintained_hits_match_verified_nearest_view_at_each_position() {
        let plan = nearest_plan();
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let mut world = World {
            existence: [(REL, public.clone())].into(),
            field_labels: [((REL, KEY), public.clone())].into(),
            ..Default::default()
        };
        let viewer = cfc::Session::authenticated(
            "viewer".into(),
            public.clone(),
            Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default()),
            vec![],
            vec![],
            0,
        );
        let index = v::Index {
            id: 0,
            metric: vector::Metric::Euclidean,
        };
        let numbers =
            |value| vector::Vector::new("numbers", &[value], &mut Fuel::new(100)).unwrap();
        let request = v::Query {
            sources: vec![v::Source {
                index,
                equality: vec![],
            }],
            target: Some(numbers(0.)),
            target_label: public.clone(),
            predicate_label: public.clone(),
            known_existence: [0].into(),
            readable: [(0, public.clone())].into(),
            key_labels: [(0, public.clone())].into(),
            mode: v::RowMode::Strict,
            after: None,
            offset: 0,
            limit: 3,
        };
        let mut image = v::Image::default();
        let mut rows = BTreeMap::new();
        image.load(index, rows.values()).unwrap();
        let mut maintained =
            v::Maintained::open(request, v::Data::Loaded(&image), &mut labels).unwrap();
        for event in 0..50u8 {
            let id = Id::from_bytes([event % 11; 32]);
            let value = f32::from(event % 7) - 3.;
            let key = RowKey { relation: REL, id };
            let position = u64::from(50 - event);
            let old = rows.remove(&id);
            if event % 5 == 4 {
                world.rows.remove(&key);
                world.row_order.remove(&key);
            } else {
                world
                    .row_order
                    .insert(key.clone(), (position, public.clone()));
                let vector = Value::Vector {
                    origin: VectorOrigin::Numbers,
                    components: vec![Component::new(value).unwrap()],
                };
                world.rows.insert(
                    key,
                    Row {
                        existence: public.clone(),
                        fields: [(KEY, Datum::new(vector, public.clone()))].into(),
                    },
                );
                rows.insert(
                    id,
                    v::Entry {
                        row: v::RowKey {
                            relation: REL.0,
                            id: id.as_bytes().to_vec(),
                        },
                        position,
                        existence: 0,
                        contribution: 0,
                        key_label: 0,
                        equality: vec![],
                        key: Some(numbers(value.into())),
                    },
                );
            }
            image.change(index, old.as_ref(), rows.get(&id)).unwrap();
            maintained
                .change(
                    index,
                    old.as_ref(),
                    rows.get(&id),
                    v::Data::Loaded(&image),
                    &mut labels,
                )
                .unwrap();
            let identity = SpaceIdentity::new(&[8; 32]);
            let expected = Evaluator::new(
                &verified,
                &world,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .query(
                QUERY,
                &[],
                &mut labels,
                10_000_000,
                &mut EvalCounters::default(),
            )
            .unwrap();
            let actual = maintained.results();
            assert_eq!(actual.label, expected.existence);
            assert_eq!(actual.hits.len(), expected.rows.len());
            for (hit, row) in actual.hits.iter().zip(expected.rows) {
                assert_eq!(&hit.cursor.row.id, row.id.as_bytes());
                let QueryOrder::Tuple { keys, .. } = &*expected.cursors[&row.id].input_order else {
                    panic!()
                };
                let QueryOrder::Field { value, .. } = &*keys[0] else {
                    panic!()
                };
                assert_eq!(value.label, hit.distance_label);
                assert_eq!(
                    *value.value,
                    Value::Number(Number::new(hit.cursor.distance))
                );
                assert!(
                    matches!(&*keys[1],QueryOrder::Scan{occurrence:Some(p),..} if *p==hit.cursor.position)
                );
            }
        }
    }
}
