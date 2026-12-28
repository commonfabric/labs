//! Which rules take the rows of a list one at a time.
use super::reads::{computes, markers, reachable, shared_nodes};
use commonfabric_core_ir::{identity::Id, plan::*};
use std::collections::BTreeSet;

/// The rows of a list that one evaluation takes, from the default of the whole
/// list to none.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Turn {
    /// `None` stands for every row.
    pub rows: Option<PendingRows>,
    /// The last row that each circle took. The first circle has the rows whose
    /// existence every reader of the list may know, and the second the others.
    pub after: [Option<Id>; 2],
}

impl Turn {
    /// Whether no row is left.
    pub fn is_over(&self) -> bool {
        self.rows.as_ref().is_some_and(PendingRows::is_empty)
    }
}

/// A change names the rows to classify. A continuation keeps the remaining
/// rows in the two circles so it can seek directly to each next row.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PendingRows {
    pub(crate) changed: BTreeSet<Id>,
    pub(crate) circles: [BTreeSet<Id>; 2],
}

impl PendingRows {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.circles.iter().all(BTreeSet::is_empty)
    }

    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.changed
            .iter()
            .chain(self.circles.iter().flatten())
            .copied()
    }

    pub fn remove(&mut self, row: &Id) {
        self.changed.remove(row);
        for circle in &mut self.circles {
            circle.remove(row);
        }
    }

    pub fn change(&mut self, rows: BTreeSet<Id>) {
        for row in rows {
            self.remove(&row);
            self.changed.insert(row);
        }
    }

    pub fn merge(&mut self, left: Self) {
        if self.is_empty() {
            *self = left;
        } else {
            self.change(left.ids().collect());
        }
    }
}

impl From<BTreeSet<Id>> for PendingRows {
    fn from(changed: BTreeSet<Id>) -> Self {
        Self {
            changed,
            ..Self::default()
        }
    }
}

/// The steps of a trigger query that take each row of a relation on its own.
pub struct RowSteps {
    pub relation: RelationId,
    /// The filters after the scan, in order, and then the step that makes the
    /// call.
    pub(crate) nodes: Vec<NodeId>,
    /// The steps that give the lists which these read, in order. They run once,
    /// before the rows.
    pub(crate) shared: BTreeSet<NodeId>,
}

impl RowSteps {
    /// Returns `None` where the event of one row can depend on another row:
    /// a step looks at several rows, a callback reads a list or anything else
    /// than single rows for each row, or two rows can send under the same key.
    pub fn new(plan: &ExecutablePlan, rule: RuleId) -> Option<Self> {
        let query = plan.queries.get(&plan.rules.get(&rule)?.query)?;
        let end = query.output.node.0 as usize;
        let senders = query.dependencies(plan).functions.into_iter();
        let mut senders = senders.filter(|id| sends(plan, *id, rule));
        let (Some(sender), None) = (senders.next(), senders.next()) else {
            return None;
        };
        let step = |at| step(plan, query, at);
        let mut calls = (0..=end).filter(|at| step(*at).is_some_and(|s| s.1 == sender));
        let (Some(mut at), None) = (calls.next(), calls.next()) else {
            return None;
        };
        let function = plan.functions.get(sender.0 as usize)?;
        let row = ValueId(function.body.parameters.len().checked_sub(1)? as u32);
        // A function that the callback calls has no row to give to the call.
        let elsewhere = markers(plan, function.calls.iter().copied())?;
        if elsewhere.contains(&RelationId(rule.0)) || !owned(&function.body, &[row], rule) {
            return None;
        }
        let mut nodes = Vec::new();
        loop {
            let (from, function, filters) = step(at)?;
            if !(filters || nodes.is_empty()) || !reads_single_rows(plan, function)? {
                return None;
            }
            nodes.push(NodeId(at as u32));
            at = from.0 as usize;
            if let Operator::Scan { relation } = query.nodes.get(at)?.operator {
                nodes.reverse();
                return Some(Self {
                    relation,
                    nodes,
                    shared: shared_nodes(query),
                });
            }
        }
    }
}

/// The input and the function of a step that works on one row at a time, and
/// whether the step returns the rows it was given.
fn step(plan: &ExecutablePlan, query: &QueryDef, at: usize) -> Option<(NodeId, FunctionId, bool)> {
    match &query.nodes.get(at)?.operator {
        Operator::Filter { from, predicate } => Some((from.node, *predicate, true)),
        Operator::Map {
            from,
            function,
            sub_key: None,
        } => Some((from.node, *function, false)),
        Operator::Project {
            from,
            sources,
            arguments,
            function,
            filter,
            first: false,
            ..
        } if reads_lengths_only(plan, *function, sources.len()) && arguments.iter().all(single) => {
            Some((from.node, *function, *filter))
        }
        _ => None,
    }
}

/// Whether `function` reads nothing but the lengths of its first `lists`
/// parameters. Other work with a list costs more in a longer one, and each row
/// would repeat it. Work that all rows share is in a function of its own.
fn reads_lengths_only(plan: &ExecutablePlan, function: FunctionId, lists: usize) -> bool {
    if lists == 0 {
        return true;
    }
    let Some(function) = plan.functions.get(function.0 as usize) else {
        return false;
    };
    let mut body = function.body.clone();
    // Reading a length is one step, however long the list is. A length that is
    // read in a nested block counts as other work.
    for step in &mut body.instructions {
        if let Operation::ArrayLen { array } = step.operation
            && (array.0 as usize) < lists
        {
            step.operation = Operation::OptionalNone;
        }
    }
    (body.used_values().iter()).all(|value| value.0 as usize >= lists)
}

/// Whether `argument` is one value that is computed before the rows, also from
/// whole lists. The label of what it reads is part of every event.
fn single(argument: &QueryArgument) -> bool {
    use QueryArgument::*;
    matches!(
        argument,
        Parameter { .. }
            | GuardedParameter { .. }
            | Constant { .. }
            | Compute { .. }
            | ComputeWithParameter { .. }
            | Shared { .. }
    )
}

/// Whether `function` or a function that it calls makes the call of `rule`.
fn sends(plan: &ExecutablePlan, function: FunctionId, rule: RuleId) -> bool {
    markers(plan, [function]).is_none_or(|found| found.contains(&RelationId(rule.0)))
}

/// Whether `function` does nothing but compute with its operands, read single
/// rows, and make model requests out of these. A whole list that it read would
/// make its cost for each row grow with the number of rows in that list.
fn reads_single_rows(plan: &ExecutablePlan, function: FunctionId) -> Option<bool> {
    use Operation::{PrincipalOf, Query, Request, RowScan};
    let single = |op: &_| match op {
        Query { .. } | RowScan { .. } => false,
        PrincipalOf { .. } | Request { .. } => true,
        op => computes(op),
    };
    // The query of a request reads its lists as sources.
    let sources = |query: &QueryDef| {
        !matches!(
            &query.nodes[..],
            [QueryNode { operator: Operator::ApplyWithArguments { sources, .. }, .. }]
                if sources.is_empty()
        )
    };
    for id in reachable(plan, [function])? {
        let function = plan.functions.get(id.0 as usize)?;
        for query in &function.effects.reads.queries {
            if sources(plan.queries.get(query)?) {
                return Some(false);
            }
        }
        if function.body.contains_op(|op| !single(op)) {
            return Some(false);
        }
    }
    Some(true)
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
            Operation::Loop { initial, body } => owned(body, &looped(row, initial, body), rule),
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

/// The parameters of a loop that hold one of `values` in every iteration. The
/// next iteration has the value only where this one passes it on.
fn looped(values: &[ValueId], initial: &[ValueId], body: &Block) -> Vec<ValueId> {
    let mut held = passed(values, initial);
    held.retain(|slot| repeats(body, &[*slot], *slot, 0));
    held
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
            repeats(body, &looped(values, initial, body), slot, depth + 1)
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
        let target = |depth, arguments: &[u32]| match repeat(depth, arguments) {
            Exit::Branch { target } => target,
            _ => unreachable!("a branch"),
        };
        let branch = |yes: &[u32], no: &[u32]| Exit::BranchIf {
            condition: ValueId(1),
            yes: target(0, yes),
            no: target(0, no),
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
        // An inner loop can replace the row before it leaves for the outer one.
        for (inner, expected) in [([0, 1], true), ([1, 0], false)] {
            let exit = Exit::BranchIf {
                condition: ValueId(1),
                yes: target(0, &inner),
                no: target(1, &[0, 1]),
            };
            let nested = Operation::Loop {
                initial: vec![ValueId(0), ValueId(1)],
                body: Box::new(block(2, vec![], exit)),
            };
            assert_eq!(repeats(vec![nested], done()), expected);
        }
    }
}
