//! Direct query inputs grouped by the observation they determine.
use super::*;

pub(super) fn visit(plan: &ExecutablePlan, budget: &mut Budget) -> Result<Map<QuerySite, Site>> {
    let mut sites = Map::new();
    for (&id, query) in &plan.queries {
        for (i, node) in query.nodes.iter().enumerate() {
            budget.charge("plan", 96)?;
            let mut site = Site::default();
            Recorder {
                site: &mut site,
                budget,
            }
            .operator(&node.operator, plan)?;
            sites.insert((id, NodeId(i as u32)), site);
        }
    }
    Ok(sites)
}

impl Recorder<'_> {
    fn argument(&mut self, kind: Aspect, value: &QueryArgument) -> Result<()> {
        let source = match *value {
            QueryArgument::Compute { function } => Source::Function(function),
            QueryArgument::ComputeWithParameter { function, id } => {
                self.observe(kind, Source::Function(function))?;
                Source::Parameter(id)
            }
            QueryArgument::Parameter { id } => Source::Parameter(id),
            QueryArgument::GuardedParameter { id, .. } => {
                self.observe(Aspect::Absence, Source::Parameter(id))?;
                Source::Parameter(id)
            }
            QueryArgument::Column { field } => Source::ArgumentColumn(field),
            QueryArgument::Constant { id } => Source::Constant(id),
        };
        self.observe(kind, source)
    }

    fn operator(&mut self, op: &Operator, plan: &ExecutablePlan) -> Result<()> {
        use Aspect::*;
        use Operator::*;
        use Source::{Column, Function, Node, Relation};

        match op {
            Scan { relation } => {
                self.site.access = Some(Access::Scan);
                self.aspects(Relation(*relation), &[Membership, Order, Slot])
            }
            Input { input, arguments } => {
                self.aspects(Source::Input(*input), &[Payload, Membership, Order])?;
                for arg in arguments.values() {
                    self.argument(Slot, arg)?;
                }
                Ok(())
            }
            PointRead {
                relation,
                reference,
            } => {
                self.site.access = Some(Access::Point);
                self.argument(Slot, reference)?;
                self.aspects(Relation(*relation), &[Membership, Absence, Payload])
            }
            CollectionPointRead {
                collection,
                reference,
            } => {
                self.site.access = Some(Access::Point);
                self.argument(Slot, reference)?;
                let source = match *collection {
                    CollectionSource::Relation { relation } => Relation(relation),
                    CollectionSource::Binding { input } => Source::Input(input),
                    CollectionSource::Query { query } => Source::Query(query),
                    CollectionSource::Field { ref field } => {
                        Source::Field(field.relation, field.field)
                    }
                };
                self.aspects(source, &[Membership, Absence, Payload])
            }
            Present { field } => self.aspects(
                Source::Field(field.relation, field.field),
                &[Membership, Payload],
            ),
            Lookup { from, field } => {
                self.site.access = Some(Access::Point);
                self.aspects(
                    Column(from.node, *field),
                    &[Slot, Membership, Absence, Payload],
                )
            }
            Filter { from, predicate } => {
                self.observe(Membership, Node(from.node))?;
                self.observe(Membership, Function(*predicate))
            }
            Map {
                from,
                function,
                sub_key,
            } => {
                self.observe(Payload, Node(from.node))?;
                self.observe(Payload, Function(*function))?;
                if let Some(key) = sub_key {
                    self.observe(Slot, Function(key.key))?;
                }
                Ok(())
            }
            Join {
                left,
                right,
                on,
                kind,
                ..
            } => {
                self.observe(Membership, Node(left.node))?;
                self.observe(Membership, Node(right.node))?;
                if matches!(kind, JoinKind::Left { .. }) {
                    self.observe(Absence, Node(right.node))?;
                }
                for key in on {
                    self.observe(Membership, Column(left.node, key.left))?;
                    self.observe(Membership, Column(right.node, key.right))?;
                }
                Ok(())
            }
            Group {
                from,
                key,
                aggregates,
                ..
            } => {
                self.observe(Membership, Node(from.node))?;
                self.observe(Slot, Function(*key))?;
                for aggregate in aggregates.values() {
                    if let Some(predicate) = aggregate.predicate {
                        self.observe(Membership, Function(predicate))?;
                    }
                    if let Some(value) = aggregate.value {
                        self.observe(Payload, Function(value))?;
                    }
                    match aggregate.kind {
                        AggregateKind::Count | AggregateKind::Average => {
                            self.observe(Count, Node(from.node))?
                        }
                        AggregateKind::Exists => self.observe(Absence, Node(from.node))?,
                        AggregateKind::Collect => self.observe(Order, Node(from.node))?,
                        _ => {}
                    }
                }
                Ok(())
            }
            Window { from, spec } => {
                self.aspects(Node(from.node), &[Membership, Count])?;
                for key in &spec.order {
                    match key.column {
                        OrderColumn::Field { field } => {
                            self.observe(Order, Column(from.node, field))?
                        }
                        OrderColumn::InputOrder => self.observe(Order, Node(from.node))?,
                        OrderColumn::RowIdentity => self.observe(Slot, Node(from.node))?,
                    }
                }
                if let WindowAnchor::Cursor { value } = &spec.anchor {
                    self.argument(Slot, value)?;
                }
                if let Some(value) = &spec.offset {
                    self.argument(Slot, value)?;
                }
                // Slice stores its exclusive end in the count argument.
                self.argument(
                    if spec.anchor == WindowAnchor::Slice {
                        Slot
                    } else {
                        Count
                    },
                    &spec.count,
                )
            }
            Sort { from, compare } => {
                self.observe(Order, Node(from.node))?;
                self.observe(Order, Function(*compare))
            }
            FirstRows { from, key, .. } | Distinct { from, key, .. } => {
                self.aspects(Node(from.node), &[Membership, Order])?;
                self.observe(Membership, Function(*key))?;
                if let FirstRows {
                    compare: Some(compare),
                    ..
                } = op
                {
                    self.observe(Order, Function(*compare))?;
                }
                Ok(())
            }
            Union { sources } => {
                for edge in sources {
                    self.aspects(Node(edge.node), &[Membership, Order])?;
                }
                Ok(())
            }
            PerRow { from, sub_plan } | PerRowRef { from, sub_plan, .. } => {
                self.aspects(Node(from.node), &[Membership, Slot])?;
                if let PerRowRef { pattern, .. } = op {
                    self.observe(Slot, Column(from.node, *pattern))?;
                }
                self.observe(Payload, Source::Application(*sub_plan))
            }
            Members { from, .. } => self.aspects(Node(from.node), &[Membership, Absence, Slot]),
            Apply { sources, function }
            | ApplyWithArguments {
                sources, function, ..
            }
            | Project {
                sources, function, ..
            } => {
                let mut aspect = Payload;
                if let Project {
                    from,
                    filter,
                    first,
                    ..
                } = op
                {
                    if *filter {
                        aspect = Membership;
                    }
                    if *first {
                        self.aspects(Node(from.node), &[Order, Absence])?;
                    }
                    self.observe(aspect, Node(from.node))?;
                }
                if let ApplyWithArguments { arguments, .. } | Project { arguments, .. } = op {
                    for argument in arguments {
                        self.argument(aspect, argument)?;
                    }
                }
                for edge in sources {
                    self.observe(aspect, Node(edge.node))?;
                }
                // The verified signature puts source arrays first. A direct
                // length operation can therefore name the edge it counts.
                if !sources.is_empty() {
                    let body = &plan.functions[function.0 as usize].body;
                    self.budget.charge("plan", body.instructions.len())?;
                    for ins in &body.instructions {
                        if let Operation::ArrayLen { array } = ins.operation
                            && let Some(edge) = sources.get(array.0 as usize)
                        {
                            self.observe(Count, Node(edge.node))?;
                        }
                    }
                }
                self.observe(aspect, Function(*function))
            }
            TextSearch {
                from, text: target, ..
            }
            | Nearest { from, target, .. }
            | RecomputedSearch { from, target, .. } => {
                if let RecomputedSearch { function, .. } = op {
                    self.observe(Order, Function(*function))?;
                } else {
                    self.site.access = Some(Access::Seek);
                }
                self.aspects(Node(from.node), &[Order, Membership])?;
                self.argument(Order, target)
            }
            IndexedSearch {
                sources,
                target,
                function,
                ..
            } => {
                self.site.access = Some(Access::Seek);
                for source in sources {
                    self.aspects(Node(source.from.node), &[Order, Membership])?;
                    for part in &source.parts {
                        self.argument(Membership, part)?;
                    }
                    if let Some(project) = source.project {
                        self.observe(Payload, Function(project))?;
                    }
                }
                self.argument(Order, target)?;
                self.observe(Order, Function(*function))
            }
        }
    }
}
