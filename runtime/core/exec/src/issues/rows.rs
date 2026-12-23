//! Which rules take the rows of a list one at a time.
use commonfabric_core_ir::plan::*;

/// The steps of a trigger query that take each row of a relation on its own.
pub struct RowSteps {
    pub relation: RelationId,
    pub(crate) scan: NodeId,
    /// The filters after the scan, in order, and then the step that makes the
    /// call.
    pub(crate) nodes: Vec<NodeId>,
}

impl RowSteps {
    /// Returns `None` where the event of one row can depend on another row:
    /// a step looks at several rows, a callback reads a list, or two rows can
    /// send under the same key.
    pub fn new(plan: &ExecutablePlan, rule: RuleId) -> Option<Self> {
        let id = plan.rules.get(&rule)?.query;
        let query = plan.queries.get(&id)?;
        let end = query.output.node.0 as usize;
        let senders = query.dependencies(plan).functions.into_iter();
        let mut senders = senders.filter(|id| sends(plan, *id, rule));
        let (Some(sender), None) = (senders.next(), senders.next()) else {
            return None;
        };
        let mut calls = (0..=end).filter(|at| step(query, *at).is_some_and(|s| s.1 == sender));
        let (Some(mut at), None) = (calls.next(), calls.next()) else {
            return None;
        };
        let body = &plan.functions.get(sender.0 as usize)?.body;
        let row = ValueId(body.parameters.len().checked_sub(1)? as u32);
        if !owned(body, &[row], rule) {
            return None;
        }
        let mut nodes = Vec::new();
        loop {
            let (from, function, filters) = step(query, at)?;
            if !(filters || nodes.is_empty()) || reads_a_list(plan, function)? {
                return None;
            }
            nodes.push(NodeId(at as u32));
            at = from.0 as usize;
            if let Operator::Scan { relation } = query.nodes.get(at)?.operator {
                nodes.reverse();
                let scan = NodeId(at as u32);
                let listing = plan.interface.listing_reads.get(&id);
                return listing.is_none_or(|edge| *edge == scan).then_some(Self {
                    relation,
                    scan,
                    nodes,
                });
            }
        }
    }
}

/// The input and the function of a step that works on one row at a time, and
/// whether the step returns the rows it was given.
fn step(query: &QueryDef, at: usize) -> Option<(NodeId, FunctionId, bool)> {
    match &query.nodes.get(at)?.operator {
        Operator::Filter { from, predicate } => Some((from.node, *predicate, true)),
        Operator::Map { from, function, .. } => Some((from.node, *function, false)),
        Operator::Project {
            from,
            sources,
            function,
            filter,
            first: false,
            ..
        } if sources.is_empty() => Some((from.node, *function, *filter)),
        _ => None,
    }
}

/// Whether `function` or a function that it calls makes the call of `rule`.
fn sends(plan: &ExecutablePlan, function: FunctionId, rule: RuleId) -> bool {
    reachable(plan, function).is_none_or(|functions| {
        functions.iter().any(|function| {
            let issue = |op: &_| matches!(op, Operation::Issue { rule: r, .. } if *r == rule);
            function.body.contains_op(issue)
        })
    })
}

/// Whether `function` can read a whole list, so that its cost for each row
/// grows with the number of rows in that list.
fn reads_a_list(plan: &ExecutablePlan, function: FunctionId) -> Option<bool> {
    use Operation::*;
    let functions = reachable(plan, function)?;
    let list = |op: &_| {
        matches!(
            op,
            Query { .. }
                | QueryRef { .. }
                | TextSearch { .. }
                | Nearest { .. }
                | RowScan { .. }
                | CollectionRead { .. }
                | OutputRead { .. }
        )
    };
    Some(
        functions
            .iter()
            .any(|function| function.body.contains_op(list)),
    )
}

/// `function` with every function that it calls, and those that compute its
/// model requests. Returns `None` where one of them runs a query over rows.
fn reachable(plan: &ExecutablePlan, function: FunctionId) -> Option<Vec<&Function>> {
    let mut pending = vec![function];
    let mut seen = PlanKeys::new();
    let mut found = Vec::new();
    while let Some(id) = pending.pop() {
        if seen.insert(id) {
            let function = plan.functions.get(id.0 as usize)?;
            pending.extend(&function.calls);
            for query in &function.effects.reads.queries {
                let [node] = &plan.queries.get(query)?.nodes[..] else {
                    return None;
                };
                match &node.operator {
                    Operator::ApplyWithArguments {
                        sources, function, ..
                    } if sources.is_empty() => pending.push(*function),
                    _ => return None,
                }
            }
            found.push(function);
        }
    }
    Some(found)
}

/// Whether every call of `rule` in `block` belongs to the row that the values
/// `row` hold.
fn owned(block: &Block, row: &[ValueId], rule: RuleId) -> bool {
    block.instructions.iter().all(|step| {
        let arm = |arm: &Arm| owned(&arm.body, &passed(row, &arm.arguments), rule);
        match &step.operation {
            Operation::Issue { rule: r, owner, .. } => {
                *r != rule || owner.is_some_and(|owner| row.contains(&owner))
            }
            Operation::Block { arm: inner } => arm(inner),
            Operation::If { yes, no, .. } => arm(yes) && arm(no),
            Operation::Switch { arms, default, .. } => {
                arms.values().chain(default.as_deref()).all(arm)
            }
            Operation::Loop { initial, body } => {
                // The next iteration has the row only where this one passes it.
                let mut row = passed(row, initial);
                row.retain(|slot| repeats(body, &[*slot], *slot, 0));
                owned(body, &row, rule)
            }
            _ => true,
        }
    })
}

/// The parameters of a nested block that hold one of `values`.
fn passed(values: &[ValueId], arguments: &[ValueId]) -> Vec<ValueId> {
    let arguments = arguments.iter().enumerate();
    let held = arguments.filter(|(_, argument)| values.contains(argument));
    held.map(|(at, _)| ValueId(at as u32)).collect()
}

/// Whether every branch in `block` back to the loop `depth` levels outside it
/// passes one of `values` to the loop's parameter `slot`.
fn repeats(block: &Block, values: &[ValueId], slot: ValueId, depth: u32) -> bool {
    let kept = |target: &Branch| {
        target.kind != BranchKind::Continue
            || target.depth != depth
            || (target.arguments.get(slot.0 as usize)).is_some_and(|value| values.contains(value))
    };
    let exit = match &block.exit {
        Exit::Branch { target } => kept(target),
        Exit::BranchIf { yes, no, .. } => kept(yes) && kept(no),
        _ => true,
    };
    let arm = |arm: &Arm| {
        let values = passed(values, &arm.arguments);
        repeats(&arm.body, &values, slot, depth + 1)
    };
    exit && block.instructions.iter().all(|step| match &step.operation {
        Operation::Block { arm: inner } => arm(inner),
        Operation::If { yes, no, .. } => arm(yes) && arm(no),
        Operation::Switch { arms, default, .. } => arms.values().chain(default.as_deref()).all(arm),
        Operation::Loop { initial, body } => {
            repeats(body, &passed(values, initial), slot, depth + 1)
        }
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: RuleId = RuleId(1);

    fn block(parameters: usize, operations: Vec<Operation>, exit: Exit) -> Block {
        Block {
            parameters: vec![TypeId(0); parameters],
            result: None,
            instructions: (operations.into_iter())
                .map(|operation| Instruction {
                    result: None,
                    operation,
                })
                .collect(),
            exit,
        }
    }

    fn call(owner: Option<u32>) -> Operation {
        Operation::Issue {
            rule: RULE,
            event: ValueId(0),
            key: ValueId(0),
            owner: owner.map(ValueId),
        }
    }

    fn done() -> Exit {
        Exit::Yield { value: None }
    }

    fn repeat(depth: u32, arguments: &[u32]) -> Exit {
        Exit::Branch {
            target: Branch {
                depth,
                kind: BranchKind::Continue,
                arguments: arguments.iter().copied().map(ValueId).collect(),
            },
        }
    }

    fn arm(arguments: &[u32], body: Block) -> Box<Arm> {
        Box::new(Arm {
            arguments: arguments.iter().copied().map(ValueId).collect(),
            body,
        })
    }

    /// Whether the calls in a function belong to its second parameter.
    fn belongs(operation: Operation) -> bool {
        owned(&block(2, vec![operation], done()), &[ValueId(1)], RULE)
    }

    #[test]
    fn a_call_belongs_to_the_row_that_every_arm_passes_on() {
        assert!(belongs(call(Some(1))));
        assert!(!belongs(call(Some(0))));
        assert!(!belongs(call(None)));
        let inner = |argument| arm(&[argument], block(1, vec![call(Some(0))], done()));
        assert!(belongs(Operation::Block { arm: inner(1) }));
        for (yes, no, expected) in [(1, 1, true), (1, 0, false), (0, 1, false)] {
            assert_eq!(
                belongs(Operation::If {
                    condition: ValueId(0),
                    yes: inner(yes),
                    no: inner(no),
                }),
                expected
            );
            assert_eq!(
                belongs(Operation::Switch {
                    value: ValueId(0),
                    arms: [(0, *inner(yes))].into_iter().collect(),
                    default: Some(inner(no)),
                }),
                expected
            );
        }
        let other = Operation::Issue {
            rule: RuleId(2),
            event: ValueId(0),
            key: ValueId(0),
            owner: None,
        };
        assert!(belongs(other));
    }

    #[test]
    fn a_loop_keeps_the_row_where_each_iteration_passes_it_on() {
        let repeats = |operations: Vec<Operation>, exit| {
            belongs(Operation::Loop {
                initial: vec![ValueId(1), ValueId(0)],
                body: Box::new(block(
                    2,
                    std::iter::once(call(Some(0))).chain(operations).collect(),
                    exit,
                )),
            })
        };
        assert!(repeats(vec![], done()));
        assert!(repeats(vec![], repeat(0, &[0, 1])));
        assert!(!repeats(vec![], repeat(0, &[1, 1])));
        let branch = |yes: &[u32], no: &[u32]| {
            let target = |arguments| match repeat(0, arguments) {
                Exit::Branch { target } => target,
                _ => unreachable!("a branch"),
            };
            Exit::BranchIf {
                condition: ValueId(1),
                yes: target(yes),
                no: target(no),
            }
        };
        assert!(repeats(vec![], branch(&[0, 1], &[0, 0])));
        assert!(!repeats(vec![], branch(&[0, 1], &[1, 0])));
        // A `continue` leaves from an inner block.
        for (passed, expected) in [([0, 1], true), ([1, 0], false)] {
            let next = || arm(&passed, block(2, vec![], repeat(1, &[0, 1])));
            let nested = [
                Operation::Block { arm: next() },
                Operation::If {
                    condition: ValueId(1),
                    yes: next(),
                    no: arm(&[], block(0, vec![], done())),
                },
                Operation::Switch {
                    value: ValueId(1),
                    arms: [(0, *next())].into_iter().collect(),
                    default: None,
                },
                Operation::Loop {
                    initial: passed.iter().copied().map(ValueId).collect(),
                    body: Box::new(block(2, vec![], repeat(1, &[0, 1]))),
                },
            ];
            for operation in nested {
                assert_eq!(repeats(vec![operation], done()), expected);
            }
        }
    }
}
