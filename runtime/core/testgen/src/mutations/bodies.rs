//! Changes to the instructions of generated functions.
//!
//! An instruction appended to a block defines a value after all the others,
//! so it changes no other instruction. The verifier checks functions in
//! order and instructions in sequence, so it reaches the change first.

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp;
use commonfabric_core_verify::PlanRejection;

use super::{Mutant, Mutation};
use crate::{
    coverage::{each_block, each_block_mut},
    schema::{ITEMS, MAIN},
};

/// The local of each generated function that holds an optional integer.
const MAYBE_INT: LocalId = LocalId(3);

pub const MUTATIONS: &[Mutation] = &[
    // Values, locals and types
    ("an operand that no instruction defines", |m| {
        let past = m.choices.below(3) as u32;
        let int = m.types.int;
        let place = place(m, |_| true, &[])?;
        let value = ValueId(place.next + past);
        append(m, &place, [(Operation::Copy { value }, Some(int))]);
        Some(PlanRejection::UndefinedValue(value))
    }),
    ("an existing operand that nothing defines", |m| {
        let missing = ValueId(9999);
        rewrite(m, |instruction| {
            *operand(&mut instruction.operation)? = missing;
            Some(PlanRejection::UndefinedValue(missing))
        })
    }),
    ("a read of a missing local", |m| {
        let int = m.types.int;
        let place = place(m, |_| true, &[])?;
        let local = LocalId(m.function(place.function).locals.len() as u32);
        append(m, &place, [(Operation::LocalGet { local }, Some(int))]);
        Some(PlanRejection::UnknownLocal(local))
    }),
    ("a read of a local that is never set", |m| {
        let int = m.types.int;
        let place = place(m, |_| true, &[])?;
        let locals = &mut m.function(place.function).locals;
        let local = LocalId(locals.len() as u32);
        locals.push(int);
        append(m, &place, [(Operation::LocalGet { local }, Some(int))]);
        Some(PlanRejection::UninitializedLocal(local))
    }),
    ("more locals than the limit", |m| {
        let int = m.types.int;
        let place = place(m, |_| true, &[])?;
        m.function(place.function).locals.resize(257, int);
        Some(PlanRejection::SizeLimit)
    }),
    ("a result of a missing type", |m| {
        let missing = TypeId(9999);
        rewrite(m, |instruction| {
            *instruction.result.as_mut()? = missing;
            Some(PlanRejection::UnknownType(missing))
        })
    }),
    ("a comparison that yields an integer", |m| {
        let int = m.types.int;
        rewrite(m, |instruction| {
            let (Operation::Not { .. }
            | Operation::BoolEq { .. }
            | Operation::IntCompare { .. }
            | Operation::NumberCompare { .. }
            | Operation::OptionalIsSome { .. }
            | Operation::RowExists { .. }
            | Operation::RefEq { .. }
            | Operation::SetHas { .. }) = instruction.operation
            else {
                return None;
            };
            instruction.result = Some(int);
            Some(PlanRejection::ResultType)
        })
    }),
    ("the negation of an integer as a condition", |m| {
        let t = m.types;
        let place = place(m, |_| true, &[t.int])?;
        let value = place.values[0];
        append(m, &place, [(Operation::Not { value }, Some(t.bool))]);
        Some(PlanRejection::OperandType)
    }),
    ("a power of integers", |m| {
        let int = m.types.int;
        let place = place(m, |_| true, &[int, int])?;
        let operation = Operation::IntArithmetic {
            op: Arithmetic::Power,
            left: place.values[0],
            right: place.values[1],
        };
        append(m, &place, [(operation, Some(int))]);
        Some(PlanRejection::InvalidNumericOperation)
    }),
    ("an optional read without a test", |m| {
        let t = m.types;
        let place = place(m, |_| true, &[])?;
        let value = ValueId(place.next);
        append(
            m,
            &place,
            [
                (Operation::LocalGet { local: MAYBE_INT }, Some(t.maybe_int)),
                (Operation::OptionalGet { value }, Some(t.int)),
            ],
        );
        Some(PlanRejection::UnprovenProjection)
    }),
    ("a union read as its other case", |m| {
        let t = m.types;
        let place = place(m, |_| true, &[t.int])?;
        let new = Operation::UnionNew {
            tag: 0,
            value: place.values[0],
        };
        let get = Operation::UnionGet {
            union: ValueId(place.next),
            tag: 1,
        };
        append(m, &place, [(new, Some(t.either)), (get, Some(t.bool))]);
        Some(PlanRejection::UnprovenProjection)
    }),
    // Library calls
    ("a missing library operation", |m| {
        let op = LibraryOpId(0x7fff_ffff);
        let text = m.types.text;
        let place = place(m, |_| true, &[])?;
        append(m, &place, [(library(op, vec![]), Some(text))]);
        Some(PlanRejection::UnknownLibraryOperation(op))
    }),
    ("a library call without its argument", |m| {
        let op = LibraryOpId(BootstrapLibraryOp::StringTrim as u32);
        let text = m.types.text;
        let place = place(m, |_| true, &[])?;
        append(m, &place, [(library(op, vec![]), Some(text))]);
        Some(PlanRejection::LibraryArity(op))
    }),
    // Control flow
    ("blocks nested past the depth limit", |m| {
        let mut operation = block(vec![], vec![]);
        for _ in 0..12 {
            operation = block(
                vec![],
                vec![Instruction {
                    result: None,
                    operation,
                }],
            );
        }
        // The encoding limits depth too, and a place in a nested block would
        // exceed that limit first.
        let main = m.plan.handlers[&MAIN].function;
        m.function(main).body.instructions.push(Instruction {
            result: None,
            operation,
        });
        Some(PlanRejection::BlockDepth)
    }),
    ("a block that lacks an argument", |m| {
        let int = m.types.int;
        let place = place(m, |_| true, &[])?;
        append(m, &place, [(block(vec![int], vec![]), None)]);
        Some(PlanRejection::BranchSignature)
    }),
    ("an arm with one more parameter", |m| {
        let int = m.types.int;
        rewrite(m, |instruction| {
            let (Operation::Block { arm } | Operation::If { yes: arm, .. }) =
                &mut instruction.operation
            else {
                return None;
            };
            arm.body.parameters.push(int);
            Some(PlanRejection::BranchSignature)
        })
    }),
    ("a loop with one more parameter", |m| {
        let int = m.types.int;
        rewrite(m, |instruction| {
            let Operation::Loop { body, .. } = &mut instruction.operation else {
                return None;
            };
            body.parameters.push(int);
            Some(PlanRejection::LoopSignature)
        })
    }),
    ("a switch that lacks an arm", |m| {
        rewrite(m, |instruction| {
            let Operation::Switch { arms, default, .. } = &mut instruction.operation else {
                return None;
            };
            arms.pop_first()?;
            *default = None;
            Some(PlanRejection::NonExhaustiveSwitch)
        })
    }),
    ("a function that yields", |m| {
        let place = place(m, |_| true, &[])?;
        m.function(place.function).body.exit = Exit::Yield { value: None };
        Some(PlanRejection::InvalidExit)
    }),
    ("a function that returns nothing", |m| {
        let unit = m.types.unit;
        let place = place(m, |_| true, &[])?;
        let signature = m.function(place.function).signature;
        let TypeDef::Signature { result, .. } = m.plan.types[signature.0 as usize] else {
            return None;
        };
        (result != unit).then_some(())?;
        m.function(place.function).body.exit = Exit::Return { value: None };
        Some(PlanRejection::InvalidExit)
    }),
    ("a call that lacks an argument", |m| {
        rewrite(m, |instruction| {
            let Operation::Call { arguments, .. } = &mut instruction.operation else {
                return None;
            };
            arguments.pop()?;
            Some(PlanRejection::FunctionSignature)
        })
    }),
    // Identifiers
    ("a missing constant", |m| {
        let missing = ConstantId(9999);
        rewrite(m, |instruction| {
            let Operation::Constant { constant } = &mut instruction.operation else {
                return None;
            };
            *constant = missing;
            Some(PlanRejection::UnknownConstant(missing))
        })
    }),
    ("a read of a missing field", |m| {
        let missing = FieldId(9999);
        rewrite(m, |instruction| {
            let Operation::RowGet { field, .. } = &mut instruction.operation else {
                return None;
            };
            *field = missing;
            Some(PlanRejection::UnknownField(missing))
        })
    }),
    ("a requirement of a missing policy", |m| {
        let missing = PolicyId(99);
        let t = m.types;
        let place = place(m, |_| true, &[t.int])?;
        let operation = Operation::LabelMeets {
            value: place.values[0],
            requirement: missing,
        };
        append(m, &place, [(operation, Some(t.bool))]);
        Some(PlanRejection::UnknownPolicy(missing))
    }),
    ("the reason of a missing parameter", |m| {
        let input = ParameterId(60);
        let reason = m.types.reason;
        let place = place(m, |_| true, &[])?;
        append(m, &place, [(Operation::ReasonOf { input }, Some(reason))]);
        Some(PlanRejection::UnknownParameter(input))
    }),
    ("the reason of a value that is always present", |m| {
        let input = ParameterId(0);
        let reason = m.types.reason;
        let place = place(m, |_| true, &[])?;
        append(m, &place, [(Operation::ReasonOf { input }, Some(reason))]);
        Some(PlanRejection::InvalidAvailability)
    }),
    // References and effects
    ("an existence test of an integer", |m| {
        let t = m.types;
        let place = place(m, |_| true, &[t.int])?;
        let row = place.values[0];
        append(m, &place, [(Operation::RowExists { row }, Some(t.bool))]);
        Some(PlanRejection::InvalidReferenceKind)
    }),
    ("the removal of a row of unknown origin", |m| {
        let t = m.types;
        let removes = |f: &Function| f.effects.removes.contains(&ITEMS);
        let place = place(m, removes, &[t.int])?;
        let refs = Operation::ArrayNew { elements: vec![] };
        let get = Operation::ArrayGet {
            array: ValueId(place.next),
            index: place.values[0],
            out_of_range: OutOfRange::Fault,
        };
        let remove = Operation::RowRemove {
            row: ValueId(place.next + 1),
        };
        append(
            m,
            &place,
            [
                (refs, Some(t.item_refs)),
                (get, Some(t.item_ref)),
                (remove, None),
            ],
        );
        Some(PlanRejection::InvalidReferenceOrigin)
    }),
    ("a pure function that reads the time", |m| {
        let time = m.types.time;
        let place = place(m, |function| !is_handler(function), &[])?;
        let value = ContextValue::Time;
        append(m, &place, [(Operation::Context { value }, Some(time))]);
        Some(PlanRejection::PureEffects)
    }),
];

/// A block that can hold a new instruction.
struct Place {
    function: FunctionId,
    /// The position of the block in the order of `each_block`.
    block: usize,
    /// A value of each type the instruction needs.
    values: Vec<ValueId>,
    /// The value that the first appended result defines.
    next: u32,
}

fn is_handler(function: &Function) -> bool {
    function.kind == FunctionKind::Handler
}

/// Selects a block, in a function that `accept` admits, which holds a value
/// of each of the types.
fn place(
    m: &mut Mutant<'_>,
    accept: impl Fn(&Function) -> bool,
    needs: &[TypeId],
) -> Option<Place> {
    let mut places = vec![];
    for id in m.generated() {
        let function = &m.plan.functions[id.0 as usize];
        if !accept(function) {
            continue;
        }
        let mut index = 0;
        each_block(&function.body, &mut |block| {
            let results = block.instructions.iter().filter_map(|i| i.result);
            let slots: Vec<_> = block.parameters.iter().copied().chain(results).collect();
            if needs.iter().all(|ty| slots.contains(ty)) {
                places.push((id, index, slots));
            }
            index += 1;
        });
    }
    let (function, block, slots) = places.get(m.choices.below(places.len()))?;
    let values = needs
        .iter()
        .map(|ty| {
            let known: Vec<_> = (0..)
                .map(ValueId)
                .zip(slots)
                .filter_map(|(id, slot)| (slot == ty).then_some(id))
                .collect();
            *m.choices.pick(&known)
        })
        .collect();
    Some(Place {
        function: *function,
        block: *block,
        values,
        next: slots.len() as u32,
    })
}

fn append<const N: usize>(
    m: &mut Mutant<'_>,
    place: &Place,
    instructions: [(Operation, Option<TypeId>); N],
) {
    let instructions = instructions.map(|(operation, result)| Instruction { result, operation });
    let mut index = 0;
    each_block_mut(&mut m.function(place.function).body, &mut |block| {
        if index == place.block {
            block.instructions.extend_from_slice(&instructions);
        }
        index += 1;
    });
}

/// Changes one instruction: the first, from a random position on, for which
/// `change` returns a rejection. For any other, `change` returns nothing and
/// leaves the instruction as it is.
fn rewrite(
    m: &mut Mutant<'_>,
    change: impl Fn(&mut Instruction) -> Option<PlanRejection>,
) -> Option<PlanRejection> {
    let functions: Vec<_> = m.generated().collect();
    let mut count = 0;
    for id in &functions {
        each_block(&m.plan.functions[id.0 as usize].body, &mut |block| {
            count += block.instructions.len();
        });
    }
    let start = m.choices.below(count);
    let mut changed = None;
    for positions in [start..count, 0..start] {
        let mut position = 0;
        for &id in &functions {
            each_block_mut(&mut m.function(id).body, &mut |block| {
                for instruction in &mut block.instructions {
                    if changed.is_none() && positions.contains(&position) {
                        changed = change(instruction);
                    }
                    position += 1;
                }
            });
        }
    }
    changed
}

/// Returns an operand of an operation that checks it before anything else.
fn operand(operation: &mut Operation) -> Option<&mut ValueId> {
    match operation {
        Operation::Not { value }
        | Operation::BoolEq { right: value, .. }
        | Operation::IntCompare { right: value, .. }
        | Operation::IntArithmetic { left: value, .. }
        | Operation::NumberArithmetic { right: value, .. }
        | Operation::RecordGet { record: value, .. }
        | Operation::OptionalIsSome { value }
        | Operation::OptionalGet { value }
        | Operation::ArrayLen { array: value }
        | Operation::RefEq { left: value, .. }
        | Operation::RowGet { row: value, .. }
        | Operation::RowSet { row: value, .. }
        | Operation::RowResolve { row: value, .. }
        | Operation::FieldGet { reference: value }
        | Operation::Send { event: value, .. }
        | Operation::LocalSet { value, .. }
        | Operation::If {
            condition: value, ..
        }
        | Operation::Switch { value, .. } => Some(value),
        _ => None,
    }
}

fn library(op: LibraryOpId, arguments: Vec<ValueId>) -> Operation {
    Operation::Library {
        op,
        arguments,
        regex: None,
    }
}

/// Returns a block that receives no arguments and yields nothing.
fn block(parameters: Vec<TypeId>, instructions: Vec<Instruction>) -> Operation {
    Operation::Block {
        arm: Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters,
                result: None,
                instructions,
                exit: Exit::Yield { value: None },
            },
        }),
    }
}
