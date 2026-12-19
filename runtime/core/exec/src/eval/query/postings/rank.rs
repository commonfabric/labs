//! Recognize the compiler's map over rank entries. Verification establishes
//! types, but a custom function with the same signature can change the score,
//! span coordinates, filtering or order. Keep those functions in the VM.

use super::*;
use Operation::*;

fn slots(values: &[ValueId], n: u32) -> bool {
    values.iter().copied().eq((0..n).map(ValueId))
}

fn literal(plan: &ExecutablePlan, step: &Instruction, expected: Literal) -> bool {
    matches!(step.operation,Operation::Constant{constant} if matches!(&plan.constants[constant.0 as usize],commonfabric_core_ir::plan::Constant::Value{value,..} if *value==expected))
}

fn set(plan: &ExecutablePlan, step: &Instruction, local: LocalId, n: u32) -> bool {
    let Operation::Block { arm } = &step.operation else {
        return false;
    };
    let [unit, assign] = arm.body.instructions.as_slice() else {
        return false;
    };
    slots(&arm.arguments, n)
        && literal(plan, unit, Literal::Unit)
        && assign.operation
            == (LocalSet {
                local,
                value: ValueId(n - 1),
            })
        && arm.body.exit
            == (Exit::Yield {
                value: Some(ValueId(n)),
            })
}

/// Each map allocates a result array at slot n, advances one local index
/// from zero through the source length, and pushes one result per iteration.
fn mapping<'a>(
    plan: &ExecutablePlan,
    steps: &'a [Instruction],
    n: u32,
    source: u32,
    local: LocalId,
) -> Option<&'a [Instruction]> {
    let [array, len, zero, init, step] = steps else {
        return None;
    };
    let Loop { initial, body } = &step.operation else {
        return None;
    };
    let [get, lt, test] = body.instructions.as_slice() else {
        return None;
    };
    let If { condition, yes, no } = &test.operation else {
        return None;
    };
    let i = n + 4;
    let entry = i + 2;
    let [unit] = no.body.instructions.as_slice() else {
        return None;
    };
    let [fetch, one, add, next, projection @ .., push, done] = yes.body.instructions.as_slice()
    else {
        return None;
    };
    let end = entry + yes.body.instructions.len() as u32 - 1;
    if array.operation != (ArrayNew { elements: vec![] })
        || len.operation
            != (ArrayLen {
                array: ValueId(source),
            })
        || !literal(plan, zero, Literal::Int { value: 0 })
        || !set(plan, init, local, n + 3)
        || !slots(initial, i)
        || get.operation != (LocalGet { local })
        || lt.operation
            != (IntCompare {
                op: Comparison::Less,
                left: ValueId(i),
                right: ValueId(n + 1),
            })
        || *condition != ValueId(i + 1)
        || !slots(&yes.arguments, entry)
        || !slots(&no.arguments, entry)
        || !literal(plan, unit, Literal::Unit)
        || no.body.exit
            != (Exit::Branch {
                target: Branch {
                    depth: 1,
                    kind: BranchKind::Leave,
                    arguments: vec![ValueId(entry)],
                },
            })
        || body.exit
            != (Exit::Branch {
                target: Branch {
                    depth: 0,
                    kind: BranchKind::Continue,
                    arguments: initial.clone(),
                },
            })
        || fetch.operation
            != (ArrayGet {
                array: ValueId(source),
                index: ValueId(i),
                out_of_range: OutOfRange::Fault,
            })
        || !literal(plan, one, Literal::Int { value: 1 })
        || add.operation
            != (IntArithmetic {
                op: Arithmetic::Add,
                left: ValueId(i),
                right: ValueId(entry + 1),
            })
        || !set(plan, next, local, entry + 3)
        || push.operation
            != (ArrayPush {
                array: ValueId(n),
                value: ValueId(end - 2),
            })
        || !literal(plan, done, Literal::Unit)
        || yes.body.exit
            != (Exit::Yield {
                value: Some(ValueId(end)),
            })
    {
        return None;
    }
    Some(projection)
}

fn record(step: &Instruction, fields: [(u32, u32); 3]) -> bool {
    matches!(&step.operation,RecordNew{fields:entries} if entries.iter().map(|f|(f.field,f.value.0)).eq(fields))
}

pub(super) fn canonical(
    plan: &ExecutablePlan,
    function: FunctionId,
    projection: Option<(RelationId, FunctionId)>,
) -> Option<&SearchSpec> {
    let body = &plan.functions[function.0 as usize].body;
    let (rank, keys, target, local) = if let Some((relation, function)) = projection {
        let [resolve, call] = mapping(plan, body.instructions.get(..5)?, 2, 0, LocalId(0))? else {
            return None;
        };
        if body.parameters.len() != 2
            || resolve.operation
                != (RowResolve {
                    relation,
                    row: ValueId(8),
                })
            || call.operation
                != (Call {
                    function,
                    arguments: vec![ValueId(12)],
                })
        {
            return None;
        }
        (5, 2, 1, 1)
    } else {
        if body.parameters.len() != 3 {
            return None;
        }
        (0, 1, 2, 0)
    };
    let SearchRanks {
        keys: k,
        target: t,
        spec,
    } = &body.instructions.get(rank)?.operation
    else {
        return None;
    };
    let n = body.parameters.len() as u32 + rank as u32 + 1;
    if k.0 != keys
        || t.0 != target
        || body.exit
            != (Exit::Return {
                value: Some(ValueId(n)),
            })
    {
        return None;
    }
    let entry = n + 6;
    let get = |r, field| RecordGet {
        record: ValueId(r),
        field,
    };
    let [position, score, item, spans, coords @ .., hit, output] = mapping(
        plan,
        &body.instructions[rank + 1..],
        n,
        n - 1,
        LocalId(local),
    )?
    else {
        return None;
    };
    let [field, start, end, span] =
        mapping(plan, coords, entry + 8, entry + 7, LocalId(local + 1))?
    else {
        return None;
    };
    let s = entry + 14;
    (position.operation == get(entry, 0)
        && score.operation == get(entry, 1)
        && item.operation
            == (ArrayGet {
                array: ValueId(0),
                index: ValueId(entry + 4),
                out_of_range: OutOfRange::Fault,
            })
        && spans.operation == get(entry, 2)
        && field.operation == get(s, 0)
        && start.operation == get(s, 1)
        && end.operation == get(s, 2)
        && record(span, [(1, s + 4), (2, s + 5), (0, s + 6)])
        && record(hit, [(0, entry + 6), (1, entry + 5), (2, entry + 8)])
        && record(output, [(0, entry + 4), (1, entry + 13), (2, entry + 5)]))
    .then_some(spec)
}
