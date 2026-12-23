//! Direct query inputs grouped by the observation they determine.
use super::*;

pub(super) fn visit(plan: &ExecutablePlan, budget: &mut Budget) -> Result<Map<QuerySite, Site>> {
    let mut sites = Map::new();
    let mut lengths = Lengths::new(&plan.functions);
    for (&id, query) in &plan.queries {
        for (i, node) in query.nodes.iter().enumerate() {
            budget.charge("plan", 96)?;
            let mut site = Site::default();
            Recorder {
                site: &mut site,
                budget,
            }
            .operator(&node.operator, &query.nodes, plan, &mut lengths)?;
            sites.insert((id, NodeId(i as u32)), site);
        }
    }
    Ok(sites)
}

impl Recorder<'_> {
    fn argument(&mut self, kind: Aspect, value: &QueryArgument) -> Result<()> {
        self.argument_aspects(&[kind], value)
    }

    fn argument_aspects(&mut self, kinds: &[Aspect], value: &QueryArgument) -> Result<()> {
        let source = match *value {
            QueryArgument::Compute { function } | QueryArgument::Shared { function, .. } => {
                Source::Function(function)
            }
            QueryArgument::ComputeWithParameter { function, id } => {
                self.aspects(Source::Function(function), kinds)?;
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
        self.aspects(source, kinds)
    }

    /// A search returns only its hits, in rank order, so the columns and
    /// callbacks of its index decide membership as well as order. The
    /// verifier requires `from` to scan the relation that declares the index.
    fn search_index(
        &mut self,
        nodes: &[QueryNode],
        from: &QueryEdge,
        index: SearchIndexId,
        plan: &ExecutablePlan,
    ) -> Result<()> {
        use Aspect::{Membership, Order, Slot};

        let def = match nodes.get(from.node.0 as usize).map(|node| &node.operator) {
            Some(&Operator::Scan { relation }) => plan
                .relations
                .get(&relation)
                .and_then(|def| def.indexes.get(&index))
                .map(|def| (relation, def)),
            _ => None,
        };
        let Some((relation, def)) = def else {
            return Err(invalid("missing search index"));
        };
        self.observe(Slot, Source::Index(relation, index))?;
        let filter = match def {
            IndexDef::Text { fields, filter, .. } => {
                for field in fields {
                    self.aspects(Source::Field(relation, field.column), &[Order, Membership])?;
                }
                filter
            }
            IndexDef::Vector { key, filter, .. } => {
                self.aspects(Source::Field(relation, *key), &[Order, Membership])?;
                filter
            }
            IndexDef::Search {
                key, filter, parts, ..
            } => {
                self.aspects(Source::Function(*key), &[Order, Membership])?;
                for part in parts {
                    self.observe(Membership, Source::Function(*part))?;
                }
                filter
            }
            _ => return Err(invalid("missing search index")),
        };
        if let Some(filter) = filter {
            self.observe(Membership, Source::Function(*filter))?;
        }
        Ok(())
    }

    fn operator(
        &mut self,
        op: &Operator,
        nodes: &[QueryNode],
        plan: &ExecutablePlan,
        lengths: &mut Lengths<'_>,
    ) -> Result<()> {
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
                    if let Some(function) = QueryArgument::shared_function(arguments)
                        && !sources.is_empty()
                    {
                        self.count_inputs(lengths, function, sources)?;
                    }
                }
                for edge in sources {
                    self.observe(aspect, Node(edge.node))?;
                }
                if !sources.is_empty() {
                    self.count_inputs(lengths, *function, sources)?;
                }
                self.observe(aspect, Function(*function))
            }
            TextSearch {
                from,
                index,
                text: target,
                ..
            }
            | Nearest {
                from,
                index,
                target,
            } => {
                self.site.access = Some(Access::Seek);
                self.aspects(Node(from.node), &[Order, Membership])?;
                self.search_index(nodes, from, *index, plan)?;
                self.argument_aspects(&[Order, Membership], target)
            }
            RecomputedSearch {
                from,
                target,
                function,
                ..
            } => {
                self.aspects(Function(*function), &[Order, Membership])?;
                self.aspects(Node(from.node), &[Order, Membership])?;
                self.argument_aspects(&[Order, Membership], target)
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
                    self.search_index(nodes, &source.from, source.index, plan)?;
                    for part in &source.parts {
                        self.argument(Membership, part)?;
                    }
                    if let Some(project) = source.project {
                        self.observe(Payload, Function(project))?;
                    }
                }
                self.argument_aspects(&[Order, Membership], target)?;
                self.aspects(Function(*function), &[Order, Membership])
            }
        }
    }

    fn count_inputs(
        &mut self,
        lengths: &mut Lengths<'_>,
        function: FunctionId,
        sources: &[QueryEdge],
    ) -> Result<()> {
        // The verified callback takes its source arrays as the first parameters.
        let summary = lengths.summary(function, self.budget)?;
        for (edge, _) in sources.iter().zip(&summary.measured).filter(|(_, m)| **m) {
            self.observe(Aspect::Count, Source::Node(edge.node))?;
        }
        Ok(())
    }
}

/// What a function does with each of its parameters.
#[derive(Eq, PartialEq)]
struct Summary {
    /// The function or one of its callees reads the length of the parameter.
    measured: Vec<bool>,
    /// The parameter can be the function's result.
    returned: Vec<bool>,
}

/// The summaries of one plan's functions. The query operators and callers
/// that reach a function share one walk of its body.
pub(super) struct Lengths<'p> {
    functions: &'p [Function],
    summaries: Map<FunctionId, Summary>,
}

impl<'p> Lengths<'p> {
    pub(super) fn new(functions: &'p [Function]) -> Self {
        Self {
            functions,
            summaries: Map::new(),
        }
    }

    fn summary(&mut self, entry: FunctionId, budget: &mut Budget) -> Result<&Summary> {
        if !self.summaries.contains_key(&entry) {
            let functions = self.functions;
            // Callees come first, so one pass settles every function
            // outside a cycle of calls. The verifier requires `calls` to
            // list each callee.
            let mut order = Vec::new();
            let mut seen = Set::from([entry]);
            let mut stack = vec![(entry, functions[entry.0 as usize].calls.iter())];
            while let Some((id, calls)) = stack.last_mut() {
                budget.charge("plan", 24)?;
                let (id, callee) = (*id, calls.next().copied());
                match callee {
                    Some(callee) => {
                        if !self.summaries.contains_key(&callee) && seen.insert(callee) {
                            stack.push((callee, functions[callee.0 as usize].calls.iter()));
                        }
                    }
                    None => {
                        order.push(id);
                        stack.pop();
                    }
                }
            }
            // A function in a cycle starts from a callee without a summary.
            // Its summary only grows, so repeat until none changes.
            let mut cyclic = false;
            loop {
                let mut changed = false;
                for &id in &order {
                    let body = &functions[id.0 as usize].body;
                    let mut trace = Counts {
                        summaries: &self.summaries,
                        slots: vec![Vec::new()],
                        measured: Vec::new(),
                        frames: Vec::new(),
                        open: false,
                    };
                    trace.block(body, &[], 0, budget)?;
                    let parameters = 1..=body.parameters.len();
                    let measured = std::mem::take(&mut trace.measured);
                    let summary = Summary {
                        measured: trace.reach(measured)[parameters.clone()].to_vec(),
                        returned: trace.reach(vec![0])[parameters].to_vec(),
                    };
                    cyclic |= trace.open;
                    changed |= self.summaries.get(&id) != Some(&summary);
                    self.summaries.insert(id, summary);
                }
                if !(cyclic && changed) {
                    break;
                }
            }
        }
        Ok(&self.summaries[&entry])
    }
}

/// Value IDs restart at zero in each block. Give each frame its own slots
/// and connect only operations that forward the array itself. Walking back
/// from ArrayLen then covers joins without evaluating loop iterations.
/// Slot zero joins the results of the function. Its parameters follow.
struct Counts<'a> {
    summaries: &'a Map<FunctionId, Summary>,
    /// The slots whose value can be the value of each slot.
    slots: Vec<Vec<usize>>,
    /// The slots whose length is read.
    measured: Vec<usize>,
    frames: Vec<(usize, usize)>,
    /// A callee had no summary yet.
    open: bool,
}

impl Counts<'_> {
    fn reach(&self, mut pending: Vec<usize>) -> Vec<bool> {
        // Each slot is expanded once, including loop-carried arguments.
        let mut reached = vec![false; self.slots.len()];
        while let Some(id) = pending.pop() {
            if !std::mem::replace(&mut reached[id], true) {
                pending.extend(&self.slots[id]);
            }
        }
        reached
    }

    fn forward(
        &mut self,
        to: usize,
        from: usize,
        args: &[ValueId],
        budget: &mut Budget,
    ) -> Result<()> {
        // Includes the work of visiting these edges from the length operands
        // and from the result.
        budget.charge("plan", 24 * args.len())?;
        for (i, arg) in args.iter().enumerate() {
            self.slots[to + i].push(from + arg.0 as usize);
        }
        Ok(())
    }

    /// Applies a callee's summary to the values passed to its parameters
    /// from `skip` on.
    fn call(
        &mut self,
        id: FunctionId,
        skip: usize,
        arguments: &[ValueId],
        base: usize,
        result: Option<usize>,
        budget: &mut Budget,
    ) -> Result<()> {
        budget.charge("plan", 24 + 24 * arguments.len())?;
        let Some(summary) = self.summaries.get(&id) else {
            self.open = true;
            return Ok(());
        };
        for (i, argument) in arguments.iter().enumerate() {
            let slot = base + argument.0 as usize;
            if summary.measured.get(skip + i) == Some(&true) {
                self.measured.push(slot);
            }
            if let Some(result) = result
                && summary.returned.get(skip + i) == Some(&true)
            {
                self.slots[result].push(slot);
            }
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
        self.slots.resize_with(limit, Vec::new);
        if let Some(&(outer, _)) = self.frames.last() {
            self.forward(base, outer, args, budget)?;
        }
        self.frames.push((base, result));
        for instruction in &block.instructions {
            let mut arm = |a: &Arm| self.block(&a.body, &a.arguments, next, budget);
            match &instruction.operation {
                Operation::ArrayLen { array } => self.measured.push(base + array.0 as usize),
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
                Operation::Call {
                    function,
                    arguments,
                } => {
                    let result = instruction.result.map(|_| next);
                    self.call(*function, 0, arguments, base, result, budget)?
                }
                // The comparator takes two elements before its captures.
                Operation::ArraySort {
                    compare, captures, ..
                } => self.call(*compare, 2, captures, base, None, budget)?,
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
            Exit::Return { value } => self.forward(0, base, value.as_slice(), budget)?,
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

    fn function(body: &Block) -> Function {
        Function {
            signature: TypeId(0),
            kind: FunctionKind::Pure,
            locals: vec![],
            body: body.clone(),
            effects: Default::default(),
            calls: body
                .instructions
                .iter()
                .filter_map(|instruction| match instruction.operation {
                    Operation::Call { function, .. }
                    | Operation::ArraySort {
                        compare: function, ..
                    } => Some(function),
                    _ => None,
                })
                .collect(),
            result_label: LabelExpr::Dynamic,
        }
    }

    /// The first body is the callback. Its sources are nodes 7, 8 and 9.
    fn counts(bodies: &[&Block], budget: &mut Budget) -> Result<Vec<Source>> {
        let functions = bodies.iter().map(|body| function(body)).collect::<Vec<_>>();
        let mut site = Site::default();
        Recorder {
            site: &mut site,
            budget,
        }
        .count_inputs(
            &mut Lengths::new(&functions),
            FunctionId(0),
            &[source(7), source(8), source(9)],
        )?;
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
            counts(&[&body], &mut Budget(4096)).unwrap(),
            [Source::Node(NodeId(9))]
        );
        assert_eq!(counts(&[&body], &mut Budget(400)).unwrap_err().rule, "D16");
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
        let consumed = counts(&[&body], &mut Budget(4096)).unwrap();
        assert_eq!(consumed.len(), 2);
        assert!(consumed.contains(&Source::Node(NodeId(8))));
        assert!(consumed.contains(&Source::Node(NodeId(9))));
    }

    fn leaf(parameters: usize, instructions: Vec<Instruction>) -> Block {
        Block {
            parameters: vec![TypeId(0); parameters],
            result: None,
            instructions,
            exit: Exit::Return { value: None },
        }
    }

    #[test]
    fn length_in_a_comparator_counts_the_captured_source() {
        let callback = leaf(
            3,
            vec![instruction(Operation::ArraySort {
                array: ValueId(0),
                compare: FunctionId(1),
                captures: vec![ValueId(2)],
            })],
        );
        let compare = leaf(
            3,
            vec![instruction(Operation::ArrayLen { array: ValueId(2) })],
        );
        assert_eq!(
            counts(&[&callback, &compare], &mut Budget(4096)).unwrap(),
            [Source::Node(NodeId(9))]
        );
    }

    #[test]
    fn length_in_a_recursive_helper_follows_arguments_it_swaps_between_calls() {
        let callback = leaf(
            3,
            vec![instruction(Operation::Call {
                function: FunctionId(1),
                arguments: vec![ValueId(0), ValueId(1), ValueId(2)],
            })],
        );
        let helper = leaf(
            3,
            vec![
                instruction(Operation::Call {
                    function: FunctionId(1),
                    arguments: vec![ValueId(1), ValueId(0), ValueId(2)],
                }),
                instruction(Operation::ArrayLen { array: ValueId(0) }),
            ],
        );
        assert_eq!(
            counts(&[&callback, &helper], &mut Budget(4096)).unwrap(),
            [7, 8].map(|i| Source::Node(NodeId(i)))
        );
    }

    #[test]
    fn length_of_a_returned_argument_follows_the_call() {
        let callback = Block {
            parameters: vec![TypeId(0); 3],
            result: None,
            instructions: vec![
                instruction(Operation::Call {
                    function: FunctionId(1),
                    arguments: vec![ValueId(2), ValueId(1)],
                }),
                instruction(Operation::ArrayLen { array: ValueId(3) }),
            ],
            exit: Exit::Return {
                value: Some(ValueId(4)),
            },
        };
        let second = Block {
            parameters: vec![TypeId(0); 2],
            result: None,
            instructions: vec![],
            exit: Exit::Return {
                value: Some(ValueId(1)),
            },
        };
        assert_eq!(
            counts(&[&callback, &second], &mut Budget(4096)).unwrap(),
            [Source::Node(NodeId(8))]
        );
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
        let plan = crate::emit::new_plan(LineageId([0; 32]));
        let mut site = Site::default();
        Recorder {
            site: &mut site,
            budget: &mut Budget(4096),
        }
        .operator(&group, &[], &plan, &mut Lengths::new(&plan.functions))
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

    #[test]
    fn a_search_observes_its_index_columns_callbacks_and_target_for_membership() {
        use Aspect::*;

        let relation = RelationId(2);
        let spec = SearchSpec::Text {
            weights: None,
            any: false,
            prefix: false,
        };
        let mut plan = crate::emit::new_plan(LineageId([0; 32]));
        plan.relations.insert(
            relation,
            RelationDef {
                row_type: TypeId(0),
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: Default::default(),
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: [
                    (
                        SearchIndexId(1),
                        IndexDef::Text {
                            site: SiteId([1; 32]),
                            fields: vec![TextSearchField {
                                column: FieldId(3),
                                weight: Number::new(1.0),
                            }],
                            filter: Some(FunctionId(5)),
                        },
                    ),
                    (
                        SearchIndexId(2),
                        IndexDef::Search {
                            site: SiteId([2; 32]),
                            key: FunctionId(6),
                            filter: Some(FunctionId(7)),
                            parts: vec![FunctionId(8)],
                            spec,
                        },
                    ),
                ]
                .into(),
                source: RelationSource::Stored,
            },
        );
        let nodes = [
            QueryNode {
                row_type: TypeId(0),
                operator: Operator::Scan { relation },
            },
            QueryNode {
                row_type: TypeId(0),
                operator: Operator::Distinct {
                    from: source(0),
                    key: FunctionId(0),
                    site: SiteId([3; 32]),
                },
            },
        ];
        let target = QueryArgument::Parameter { id: ParameterId(4) };
        let observe = |operator: &Operator| {
            let mut site = Site::default();
            Recorder {
                site: &mut site,
                budget: &mut Budget(4096),
            }
            .operator(operator, &nodes, &plan, &mut Lengths::new(&plan.functions))
            .map(|()| {
                site.observations
                    .into_iter()
                    .map(|o| (o.aspect, o.source))
                    .collect::<Vec<_>>()
            })
        };
        let text = |from| Operator::TextSearch {
            from,
            index: SearchIndexId(1),
            text: target.clone(),
            mode: TextMatch::All,
            prefix: false,
        };
        assert_eq!(
            observe(&text(source(0))).unwrap(),
            [
                (Order, Source::Node(NodeId(0))),
                (Membership, Source::Node(NodeId(0))),
                (Slot, Source::Index(relation, SearchIndexId(1))),
                (Order, Source::Field(relation, FieldId(3))),
                (Membership, Source::Field(relation, FieldId(3))),
                (Membership, Source::Function(FunctionId(5))),
                (Order, Source::Parameter(ParameterId(4))),
                (Membership, Source::Parameter(ParameterId(4))),
            ]
        );
        // Only a scan supplies the relation that declares the index.
        assert_eq!(observe(&text(source(1))).unwrap_err().rule, "PLAN-7");
        let indexed = Operator::IndexedSearch {
            sources: vec![IndexedSearchSource {
                from: source(0),
                index: SearchIndexId(2),
                parts: vec![QueryArgument::Constant { id: ConstantId(9) }],
                project: None,
            }],
            target,
            rows: TypeId(0),
            function: FunctionId(10),
            site: SiteId([4; 32]),
        };
        assert_eq!(
            observe(&indexed).unwrap(),
            [
                (Order, Source::Node(NodeId(0))),
                (Membership, Source::Node(NodeId(0))),
                (Slot, Source::Index(relation, SearchIndexId(2))),
                (Order, Source::Function(FunctionId(6))),
                (Membership, Source::Function(FunctionId(6))),
                (Membership, Source::Function(FunctionId(8))),
                (Membership, Source::Function(FunctionId(7))),
                (Membership, Source::Constant(ConstantId(9))),
                (Order, Source::Parameter(ParameterId(4))),
                (Membership, Source::Parameter(ParameterId(4))),
                (Order, Source::Function(FunctionId(10))),
                (Membership, Source::Function(FunctionId(10))),
            ]
        );
    }
}
