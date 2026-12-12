//! Declared views, ordered indexes, and view dependencies.

use super::*;

const ARG: ParameterId = ParameterId(0);

fn edge(node: u32, row_type: TypeId) -> QueryEdge {
    QueryEdge {
        node: NodeId(node),
        row_type,
    }
}

fn scan(relation: Relation) -> QueryNode {
    QueryNode {
        row_type: relation.row,
        operator: Operator::Scan {
            relation: relation.id,
        },
    }
}

fn order(field: FieldId, direction: Direction) -> Vec<OrderKey> {
    vec![
        OrderKey {
            column: OrderColumn::Field { field },
            direction,
        },
        OrderKey {
            column: OrderColumn::RowIdentity,
            direction: Direction::Ascending,
        },
    ]
}

fn window(from: QueryEdge, order: Vec<OrderKey>, count: ConstantId) -> QueryNode {
    QueryNode {
        row_type: from.row_type,
        operator: Operator::Window {
            from,
            spec: Window {
                order,
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: count },
            },
        },
    }
}

fn view(
    builder: &mut PlanBuilder,
    id: ViewId,
    nodes: Vec<QueryNode>,
    relations: &[Relation],
    param: Option<TypeId>,
    mode: RowSetMode,
) {
    let query = QueryId(id.0);
    let output = edge(nodes.len() as u32 - 1, nodes.last().unwrap().row_type);
    let mut inputs = relations
        .iter()
        .map(|r| ViewInput::Relation { relation: r.id })
        .collect::<std::collections::BTreeSet<_>>();
    let definition = QueryDef {
        parameters: param
            .into_iter()
            .map(|ty| Parameter {
                id: ARG,
                ty,
                source: ParameterSource::Caller,
            })
            .collect(),
        nodes,
        output: output.clone(),
        viewer_dependent: false,
        inputs: inputs.clone(),
        identity: ElementIdentity::Untraced,
        row_set_mode: mode,
        evaluation: Evaluation::Recompute,
        guards: vec![],
    };
    inputs.insert(ViewInput::PolicyPosition);
    inputs.insert(ViewInput::GrantPosition);
    for relation in relations {
        inputs.extend(
            builder.plan.relations[&relation.id]
                .fields
                .keys()
                .map(|&field| ViewInput::Override {
                    field: FieldUse {
                        relation: relation.id,
                        field,
                    },
                }),
        );
    }
    builder.plan.queries.insert(query, definition);
    builder.plan.views.insert(
        id,
        ViewDef {
            query,
            row_type: output.row_type,
            demand: Demand::Cold,
            inputs,
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
}

fn filter(from: QueryEdge, function: FunctionId) -> QueryNode {
    QueryNode {
        row_type: from.row_type,
        operator: Operator::Project {
            from,
            sources: vec![],
            arguments: vec![QueryArgument::Parameter { id: ARG }],
            function,
            filter: true,
            first: false,
        },
    }
}

fn join(
    builder: &mut PlanBuilder,
    left: QueryEdge,
    right: QueryEdge,
    key: JoinKey,
    site: u8,
) -> QueryNode {
    let mut fields = match &builder.plan.types[left.row_type.0 as usize] {
        TypeDef::Row { fields } => fields.clone(),
        _ => unreachable!(),
    };
    let TypeDef::Row { fields: other } = &builder.plan.types[right.row_type.0 as usize] else {
        unreachable!()
    };
    for (&field, ty) in other {
        assert!(fields.insert(field, ty.clone()).is_none());
    }
    let row_type = builder.ty(TypeDef::Row { fields });
    QueryNode {
        row_type,
        operator: Operator::Join {
            left,
            right,
            on: vec![key],
            kind: JoinKind::Inner,
            site: SiteId([site; 32]),
        },
    }
}

impl Board {
    pub(super) fn views(&self, builder: &mut PlanBuilder) {
        let count = builder.constant(Value::Int(WINDOW_ROWS));
        let backlinks_limit = builder.constant(Value::Int(200));
        let activity = order(ACTIVITY_AT, Direction::Descending);
        let filing = order(NUMBER, Direction::Ascending);
        let indexes = &mut builder.plan.relations.get_mut(&TOPICS).unwrap().indexes;
        indexes.insert(
            ACTIVITY_INDEX,
            IndexDef::Ordered {
                keys: activity.clone(),
            },
        );
        indexes.insert(
            FILING_INDEX,
            IndexDef::Ordered {
                keys: filing.clone(),
            },
        );
        indexes.insert(
            TEXT_INDEX,
            IndexDef::Text {
                site: SiteId([0x54; 32]),
                fields: vec![
                    TextSearchField {
                        column: TITLE,
                        weight: Number::new(2.0),
                    },
                    TextSearchField {
                        column: BODY,
                        weight: Number::new(1.0),
                    },
                ],
                filter: None,
            },
        );
        view(
            builder,
            ACTIVITY,
            vec![
                scan(self.topics),
                window(edge(0, self.topics.row), activity, count),
            ],
            &[self.topics],
            None,
            RowSetMode::Strict,
        );
        view(
            builder,
            LISTING,
            vec![
                scan(self.topics),
                window(edge(0, self.topics.row), filing.clone(), count),
            ],
            &[self.topics],
            None,
            RowSetMode::Strict,
        );
        let topic = self.equals(builder, self.topics, NUMBER, self.int);
        view(
            builder,
            DETAIL,
            vec![
                scan(self.topics),
                filter(edge(0, self.topics.row), topic),
                window(edge(1, self.topics.row), filing.clone(), self.one),
            ],
            &[self.topics],
            Some(self.int),
            RowSetMode::Skip,
        );
        for (id, relation, field) in [
            (DETAIL_COMMENTS, self.comments, COMMENT_TOPIC),
            (DETAIL_LINKS, self.links, LINK_TOPIC),
        ] {
            let predicate = self.equals(builder, relation, field, self.topics.reference);
            view(
                builder,
                id,
                vec![scan(relation), filter(edge(0, relation.row), predicate)],
                &[relation],
                Some(self.topics.reference),
                RowSetMode::Skip,
            );
        }

        let mut predicate = Body::new(vec![self.int, self.mentions.row]);
        let target = predicate.read(self.mentions, ValueId(1), TARGET_NUMBER, self.int);
        let source = predicate.read(self.mentions, ValueId(1), SOURCE_NUMBER, self.int);
        let other = predicate.value(
            self.boolean,
            Operation::IntCompare {
                op: Comparison::NotEqual,
                left: source,
                right: target,
            },
        );
        let selected = predicate.value(
            self.boolean,
            Operation::IntCompare {
                op: Comparison::Equal,
                left: target,
                right: ValueId(0),
            },
        );
        // Compare the selected flag with true only for a non-self mention.
        let selected = predicate.value(
            self.boolean,
            Operation::If {
                condition: other,
                yes: Box::new(Arm {
                    arguments: vec![selected],
                    body: Block {
                        parameters: vec![self.boolean],
                        result: Some(self.boolean),
                        instructions: vec![],
                        exit: Exit::Yield {
                            value: Some(ValueId(0)),
                        },
                    },
                }),
                no: Box::new(Arm {
                    arguments: vec![other],
                    body: Block {
                        parameters: vec![self.boolean],
                        result: Some(self.boolean),
                        instructions: vec![],
                        exit: Exit::Yield {
                            value: Some(ValueId(0)),
                        },
                    },
                }),
            },
        );
        let predicate = predicate.finish(builder, FunctionKind::Pure, self.boolean, Some(selected));
        let number_type = row_type(builder, &[(SOURCE_NUMBER, self.int)]);
        let mut source_number = Body::new(vec![self.mentions.row]);
        let number = source_number.read(self.mentions, ValueId(0), SOURCE_NUMBER, self.int);
        let record = source_number.record(number_type, &[(SOURCE_NUMBER, number)]);
        let source_number =
            source_number.finish(builder, FunctionKind::Pure, number_type, Some(record));
        let numbers = QueryNode {
            row_type: number_type,
            operator: Operator::Map {
                from: edge(1, self.mentions.row),
                function: source_number,
                sub_key: None,
            },
        };
        let mut key = Body::new(vec![number_type]);
        let number = key.get(ValueId(0), SOURCE_NUMBER, self.int);
        let key = key.finish(builder, FunctionKind::Pure, self.int, Some(number));
        let distinct = QueryNode {
            row_type: number_type,
            operator: Operator::Distinct {
                from: edge(2, number_type),
                key,
                site: SiteId([0x64; 32]),
            },
        };
        let backlinks = join(
            builder,
            edge(3, number_type),
            edge(4, self.topics.row),
            JoinKey {
                left: SOURCE_NUMBER,
                right: NUMBER,
            },
            0x61,
        );
        let backlink_type = backlinks.row_type;
        let source_fields = [(NUMBER, self.int), (TITLE, self.text), (FILED, self.time)];
        let source_type = row_type(builder, &source_fields);
        let mut project = Body::new(vec![backlink_type]);
        let fields = source_fields.map(|(field, ty)| (field, project.get(ValueId(0), field, ty)));
        let record = project.record(source_type, &fields);
        let project = project.finish(builder, FunctionKind::Pure, source_type, Some(record));
        let project = QueryNode {
            row_type: source_type,
            operator: Operator::Map {
                from: edge(5, backlink_type),
                function: project,
                sub_key: None,
            },
        };
        for (id, mode) in [
            (MENTIONED_BY, RowSetMode::Skip),
            (STRICT_BACKLINKS, RowSetMode::Strict),
        ] {
            view(
                builder,
                id,
                vec![
                    scan(self.mentions),
                    filter(edge(0, self.mentions.row), predicate),
                    numbers.clone(),
                    distinct.clone(),
                    scan(self.topics),
                    backlinks.clone(),
                    project.clone(),
                    window(edge(6, source_type), filing.clone(), backlinks_limit),
                ],
                &[self.mentions, self.topics],
                Some(self.int),
                mode,
            );
        }

        view(
            builder,
            TEXT_SEARCH,
            vec![
                scan(self.topics),
                QueryNode {
                    row_type: self.topics.row,
                    operator: Operator::TextSearch {
                        from: edge(0, self.topics.row),
                        index: TEXT_INDEX,
                        text: QueryArgument::Parameter { id: ARG },
                        mode: TextMatch::All,
                        prefix: true,
                    },
                },
                window(
                    edge(1, self.topics.row),
                    vec![
                        OrderKey {
                            column: OrderColumn::InputOrder,
                            direction: Direction::Ascending,
                        },
                        OrderKey {
                            column: OrderColumn::RowIdentity,
                            direction: Direction::Ascending,
                        },
                    ],
                    count,
                ),
            ],
            &[self.topics],
            Some(self.text),
            RowSetMode::Strict,
        );
        view(
            builder,
            TOTAL_FILED,
            vec![scan(self.counters)],
            &[self.counters],
            None,
            RowSetMode::Strict,
        );

        // Carry only the comment's topic and text into the two-hop join.
        let comment_fields = [
            (COMMENT_TOPIC, self.topics.reference),
            (COMMENT_TEXT, self.text),
        ];
        let comment_row = row_type(builder, &comment_fields);
        let mut project = Body::new(vec![self.comments.row]);
        let fields = comment_fields
            .map(|(field, ty)| (field, project.read(self.comments, ValueId(0), field, ty)));
        let record = project.record(comment_row, &fields);
        let project = project.finish(builder, FunctionKind::Pure, comment_row, Some(record));
        let first = join(
            builder,
            edge(1, comment_row),
            edge(2, self.mentions.row),
            JoinKey {
                left: COMMENT_TOPIC,
                right: SOURCE,
            },
            0x62,
        );
        let second = join(
            builder,
            edge(3, first.row_type),
            edge(4, self.topics.row),
            JoinKey {
                left: TARGET_NUMBER,
                right: NUMBER,
            },
            0x63,
        );
        view(
            builder,
            TWO_HOP,
            vec![
                scan(self.comments),
                QueryNode {
                    row_type: comment_row,
                    operator: Operator::Map {
                        from: edge(0, self.comments.row),
                        function: project,
                        sub_key: None,
                    },
                },
                scan(self.mentions),
                first,
                scan(self.topics),
                second,
            ],
            &[self.comments, self.mentions, self.topics],
            None,
            RowSetMode::Strict,
        );
    }

    fn equals(
        &self,
        builder: &mut PlanBuilder,
        relation: Relation,
        field: FieldId,
        ty: TypeId,
    ) -> FunctionId {
        let mut body = Body::new(vec![ty, relation.row]);
        let left = body.read(relation, ValueId(1), field, ty);
        let right = ValueId(0);
        let matched = body.value(
            self.boolean,
            if ty == self.int {
                Operation::IntCompare {
                    op: Comparison::Equal,
                    left,
                    right,
                }
            } else {
                Operation::RefEq { left, right }
            },
        );
        body.finish(builder, FunctionKind::Pure, self.boolean, Some(matched))
    }
}
