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
                    if let Some(empty) = aggregate.empty
                        && matches!(
                            aggregate.kind,
                            AggregateKind::Sum
                                | AggregateKind::Min
                                | AggregateKind::Max
                                | AggregateKind::Average
                        )
                    {
                        self.observe(Payload, Source::Constant(empty))?;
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
                if !sources.is_empty() {
                    let body = &plan.functions[function.0 as usize].body;
                    self.count_inputs(body, sources)?;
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

    fn count_inputs(&mut self, body: &Block, sources: &[QueryEdge]) -> Result<()> {
        let mut trace = Counts::default();
        trace.block(body, &[], 0, self.budget)?;
        // Each slot is expanded once, including loop-carried arguments.
        // The verified callback takes its source arrays as the first slots.
        while let Some(id) = trace.pending.pop() {
            let slot = &mut trace.slots[id];
            if !slot.visited {
                slot.visited = true;
                if let Some(edge) = sources.get(id) {
                    self.observe(Aspect::Count, Source::Node(edge.node))?;
                }
                trace.pending.append(&mut slot.inputs);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Slot {
    inputs: Vec<usize>,
    visited: bool,
}

/// Value IDs restart at zero in each block. Give each frame its own slots
/// and connect only operations that forward the array itself. Walking back
/// from ArrayLen then covers joins without evaluating loop iterations.
#[derive(Default)]
struct Counts {
    slots: Vec<Slot>,
    pending: Vec<usize>,
    frames: Vec<(usize, usize)>,
}

impl Counts {
    fn forward(
        &mut self,
        to: usize,
        from: usize,
        args: &[ValueId],
        budget: &mut Budget,
    ) -> Result<()> {
        // Includes the work of visiting these edges from the length operands.
        budget.charge("plan", 24 * args.len())?;
        for (i, arg) in args.iter().enumerate() {
            self.slots[to + i].inputs.push(from + arg.0 as usize);
        }
        Ok(())
    }

    fn block(
        &mut self,
        block: &Block,
        args: &[ValueId],
        result: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        // Independent verification bounds the depth and validates each
        // argument, branch target and result slot before this walk.
        let base = self.slots.len();
        let mut next = base + block.parameters.len();
        let limit = next + block.instructions.len();
        budget.charge("plan", 24 + 32 * (limit - base))?;
        self.slots.resize_with(limit, Slot::default);
        if let Some(&(outer, _)) = self.frames.last() {
            self.forward(base, outer, args, budget)?;
        }
        self.frames.push((base, result));
        for instruction in &block.instructions {
            let mut arm = |a: &Arm| self.block(&a.body, &a.arguments, next, budget);
            match &instruction.operation {
                Operation::ArrayLen { array } => self.pending.push(base + array.0 as usize),
                Operation::Copy { value } => self.forward(next, base, &[*value], budget)?,
                Operation::Block { arm: nested } => arm(nested)?,
                Operation::If { yes, no, .. } => {
                    arm(yes)?;
                    arm(no)?;
                }
                Operation::Switch { arms, default, .. } => {
                    for case in arms.values().chain(default.as_deref()) {
                        arm(case)?;
                    }
                }
                Operation::Loop { initial, body } => self.block(body, initial, next, budget)?,
                _ => {}
            }
            next += usize::from(instruction.result.is_some());
        }
        let mut branch = |target: &Branch| {
            let (params, output) = self.frames[self.frames.len() - 1 - target.depth as usize];
            let to = match target.kind {
                BranchKind::Leave => output,
                BranchKind::Continue => params,
            };
            self.forward(to, base, &target.arguments, budget)
        };
        match &block.exit {
            Exit::Yield { value } => self.forward(result, base, value.as_slice(), budget)?,
            Exit::Branch { target } => branch(target)?,
            Exit::BranchIf { yes, no, .. } => {
                branch(yes)?;
                branch(no)?;
            }
            _ => {}
        }
        self.frames.pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instruction(operation: Operation) -> Instruction {
        Instruction {
            operation,
            result: Some(TypeId(0)),
        }
    }

    fn source(i: u32) -> QueryEdge {
        QueryEdge {
            node: NodeId(i),
            row_type: TypeId(0),
        }
    }

    fn counts(body: &Block, budget: &mut Budget) -> Result<Vec<Source>> {
        let mut site = Site::default();
        Recorder {
            site: &mut site,
            budget,
        }
        .count_inputs(body, &[source(7), source(8), source(9)])?;
        Ok(site
            .observations
            .into_iter()
            .filter(|o| o.aspect == Aspect::Count)
            .map(|o| o.source)
            .collect())
    }

    #[test]
    fn length_in_an_arm_follows_its_argument_and_excludes_non_source_arrays() {
        let arm = |input| {
            Box::new(Arm {
                arguments: vec![ValueId(input)],
                body: Block {
                    parameters: vec![TypeId(0)],
                    result: Some(TypeId(1)),
                    instructions: vec![instruction(Operation::ArrayLen { array: ValueId(0) })],
                    exit: Exit::Yield {
                        value: Some(ValueId(1)),
                    },
                },
            })
        };
        let body = Block {
            parameters: vec![TypeId(0); 5],
            result: None,
            instructions: vec![
                instruction(Operation::Copy { value: ValueId(2) }),
                instruction(Operation::If {
                    condition: ValueId(4),
                    yes: arm(5),
                    no: arm(3),
                }),
            ],
            exit: Exit::Return {
                value: Some(ValueId(6)),
            },
        };
        assert_eq!(
            counts(&body, &mut Budget(4096)).unwrap(),
            [Source::Node(NodeId(9))]
        );
        assert_eq!(counts(&body, &mut Budget(400)).unwrap_err().rule, "D16");
    }

    #[test]
    fn length_of_a_loop_result_includes_both_sides_of_a_swap() {
        let body = Block {
            parameters: vec![TypeId(0); 4],
            result: None,
            instructions: vec![
                instruction(Operation::Loop {
                    initial: vec![ValueId(1), ValueId(2), ValueId(3)],
                    body: Box::new(Block {
                        parameters: vec![TypeId(0); 3],
                        result: Some(TypeId(0)),
                        instructions: vec![],
                        exit: Exit::BranchIf {
                            condition: ValueId(2),
                            yes: Branch {
                                depth: 0,
                                kind: BranchKind::Continue,
                                arguments: vec![ValueId(1), ValueId(0), ValueId(2)],
                            },
                            no: Branch {
                                depth: 0,
                                kind: BranchKind::Leave,
                                arguments: vec![ValueId(0)],
                            },
                        },
                    }),
                }),
                instruction(Operation::ArrayLen { array: ValueId(4) }),
            ],
            exit: Exit::Return {
                value: Some(ValueId(5)),
            },
        };
        let consumed = counts(&body, &mut Budget(4096)).unwrap();
        assert_eq!(consumed.len(), 2);
        assert!(consumed.contains(&Source::Node(NodeId(8))));
        assert!(consumed.contains(&Source::Node(NodeId(9))));
    }

    #[test]
    fn only_aggregates_that_use_empty_defaults_observe_their_payloads() {
        use AggregateKind::*;
        let aggregates = [Sum, Min, Max, Average, Count, Exists]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                (
                    FieldId(i as u32),
                    Aggregate {
                        value: (i < 4).then_some(FunctionId(1)),
                        kind,
                        predicate: None,
                        empty: Some(ConstantId(i as u32)),
                    },
                )
            })
            .collect();
        let group = Operator::Group {
            from: source(1),
            key: FunctionId(0),
            aggregates,
            site: SiteId([0; 32]),
        };
        let mut site = Site::default();
        Recorder {
            site: &mut site,
            budget: &mut Budget(4096),
        }
        .operator(&group, &crate::emit::new_plan(LineageId([0; 32])))
        .unwrap();
        let defaults = site
            .observations
            .iter()
            .filter_map(|o| match o.source {
                Source::Constant(id) => Some((o.aspect, id.0)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(defaults, [0, 1, 2, 3].map(|i| (Aspect::Payload, i)));
    }
}
