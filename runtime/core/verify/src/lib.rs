//! Verifies executable plans and bootstrap scalar programs.

#![forbid(unsafe_code)]

mod css;
pub use css::{refused_declaration, safe_style};

mod plan;
mod prediction;
pub use prediction::{Needs, predictable};
pub mod ref_writes;
pub mod upgrade;

#[cfg(not(target_arch = "wasm32"))]
pub use plan::{StoredPlan, with_plan_imports};

pub use plan::{
    BOOTSTRAP_EXECUTION_PROFILE, BootstrapLibraryOp, Equality, Filter, InstalledPlan, Lookup,
    MemberColumn, MemberQuery, MemberResult, Operand, PlanRejection, PlanSchema, ReferenceLookup,
    StoredRow, Test, TextEditor, Translation, VerifiedPlan, component_hands_out,
    component_stands_alone, computed_drawing_attribute, copies, declared_lookup, drawing_attribute,
    drawing_element, drawn_properties, emptied_property, hands_out, hands_out_inside,
    member_lookup, numeric_window_sort, plain_columns, plain_type, reads_only_length,
    reference_lookup, row_field_sort, row_lookup, safe_property, safe_url, sorted_window_key,
    url_parameter, verify_plan, verify_plan_with_imports, viewer_property,
};
#[cfg(feature = "measure")]
pub use plan::{CHECKS, REFUSED, UNDECLARED};

use commonfabric_core_ir::function::{
    Arm, Block, Exit, Function, FunctionId, Operation, Program, Type, Value, ValueId,
};

/// Checks the positional schema before a reader can be resolved by a host.
/// An unrecognized policy reference cannot stand in for a dynamic principal.
pub fn reader_parameters(atom: &commonfabric_core_ir::plan::PolicyAtom) -> bool {
    use commonfabric_core_ir::plan::{AtomParameter as P, ContextValue, atom_kind};
    match (atom.kind, atom.parameters.as_slice()) {
        (
            atom_kind::USER | atom_kind::SERVICE | atom_kind::DISPLAYABLE_TO_USER,
            [P::Principal { value }],
        ) => !value.index_key().is_empty(),
        (atom_kind::USER, [P::Input { .. }])
        | (
            atom_kind::USER | atom_kind::SERVICE | atom_kind::DISPLAYABLE_TO_USER,
            [
                P::Context {
                    value: ContextValue::Principal,
                },
            ],
        ) => true,
        (atom_kind::CAVEAT, _) => atom.caveat().is_some_and(|(name, source)| {
            use commonfabric_core_kernel::Atom;
            matches!(Atom::caveat(name, source), Some(Atom::Caveat { kind, .. }) if kind == name)
        }),
        (atom_kind::EXPIRES, [P::Time { ticks }]) => *ticks >= 0,
        (atom_kind::TTL, [P::Int { value }]) => *value >= 0,
        (atom_kind::MODULE_POLICY, _) => atom.module_reference().is_some(),
        _ => false,
    }
}

const MAX_DEPTH: usize = 32;
const MAX_FUNCTIONS: usize = 1_024;
const MAX_SLOTS: usize = 1_024;
const MAX_ITEMS: usize = 65_536;
const MAX_CONSTANT_UNITS: usize = 1_048_576;

pub use commonfabric_core_oplib::text::MAX_STRING_UNITS;

/// The rule that caused a function to be refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    SizeLimit,
    BlockDepth,
    ParameterSignature,
    UndefinedValue,
    OperandType,
    ResultType,
    BranchSignature,
    InvalidExit,
    NonCanonicalNumber,
    UnresolvedFunction,
    CallSignature,
    LoopSignature,
}

/// A read-only handle whose function and every reachable call passed verification.
pub struct VerifiedFunction<'a> {
    function: &'a Function,
    functions: &'a [Function],
}

impl<'a> VerifiedFunction<'a> {
    /// Exposes the verified function to an interpreter.
    pub fn function(&self) -> &'a Function {
        self.function
    }

    /// Resolves a function in this same verified function table.
    pub fn callee(&self, id: FunctionId) -> Option<&'a Function> {
        self.functions.get(usize::from(id.0))
    }
}

/// A read-only module whose function table and bodies passed verification.
pub struct VerifiedProgram<'a>(&'a [Function]);

impl<'a> VerifiedProgram<'a> {
    /// Selects one verified function from this module.
    pub fn entry(&self, id: FunctionId) -> Option<VerifiedFunction<'a>> {
        Some(VerifiedFunction {
            function: self.0.get(usize::from(id.0))?,
            functions: self.0,
        })
    }
}

/// An immutable decoded scalar module and the digest of its canonical bytes.
pub struct InstalledProgram {
    program: Program,
    digest: [u8; 32],
}

#[derive(Debug, Eq, PartialEq)]
pub enum InstallError {
    Encoding(commonfabric_core_ir::function::codec::Error),
    Verification(Rejection),
}

impl InstalledProgram {
    /// Strictly decodes and verifies once. Entry lookups reuse that verification.
    pub fn install(bytes: &[u8]) -> Result<Self, InstallError> {
        use commonfabric_core_ir::function::codec;
        let program = codec::decode(bytes).map_err(InstallError::Encoding)?;
        verify_program(&program).map_err(InstallError::Verification)?;
        let digest = codec::hash(&program).map_err(InstallError::Encoding)?;
        Ok(Self { program, digest })
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn entry(&self, id: FunctionId) -> Option<VerifiedFunction<'_>> {
        VerifiedProgram(&self.program.functions).entry(id)
    }
}

/// Checks a standalone function, with no callable function table.
pub fn verify(function: &Function) -> Result<VerifiedFunction<'_>, Rejection> {
    Verifier::new(&[]).function(function)?;
    Ok(VerifiedFunction {
        function,
        functions: &[],
    })
}

/// Checks all function bodies and calls against one closed signature table.
pub fn verify_program(program: &Program) -> Result<VerifiedProgram<'_>, Rejection> {
    let functions = program.functions.as_slice();
    if functions.is_empty() || functions.len() > MAX_FUNCTIONS {
        return Err(Rejection::SizeLimit);
    }
    let mut verifier = Verifier::new(functions);
    for function in functions {
        verifier.function(function)?;
    }
    Ok(VerifiedProgram(functions))
}
/// Checks a constant or host-provided scalar value before it enters the interpreter.
pub fn verify_value(value: &Value) -> Result<(), Rejection> {
    match value {
        Value::Number(bits) if f64::from_bits(*bits).is_nan() && *bits != 0x7ff8_0000_0000_0000 => {
            Err(Rejection::NonCanonicalNumber)
        }
        Value::String(units) if units.len() > MAX_STRING_UNITS => Err(Rejection::SizeLimit),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy)]
struct LoopTarget<'a> {
    parameters: &'a [Type],
    result: Type,
}

struct Verifier<'a> {
    functions: &'a [Function],
    result: Type,
    remaining: usize,
    constant_units: usize,
}

impl<'a> Verifier<'a> {
    fn new(functions: &'a [Function]) -> Self {
        Self {
            functions,
            result: Type::Unit,
            remaining: MAX_ITEMS,
            constant_units: MAX_CONSTANT_UNITS,
        }
    }

    fn function(&mut self, function: &Function) -> Result<(), Rejection> {
        if function.parameters.len() > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        if function.parameters != function.body.parameters {
            return Err(Rejection::ParameterSignature);
        }
        self.result = function.result;
        self.block(&function.body, None, None, 0)
    }

    fn spend(&mut self, count: usize) -> Result<(), Rejection> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .ok_or(Rejection::SizeLimit)?;
        Ok(())
    }

    fn block(
        &mut self,
        block: &Block,
        yielded: Option<Type>,
        loop_target: Option<LoopTarget<'_>>,
        depth: usize,
    ) -> Result<(), Rejection> {
        if depth > MAX_DEPTH {
            return Err(Rejection::BlockDepth);
        }
        let Some(slots) = block.parameters.len().checked_add(block.instructions.len()) else {
            return Err(Rejection::SizeLimit);
        };
        if slots > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        self.spend(slots + 1)?;
        let mut types = block.parameters.clone();
        for instruction in &block.instructions {
            let result = match &instruction.operation {
                Operation::Constant(value) => {
                    verify_value(value)?;
                    if let Value::String(units) = value {
                        self.constant_units = self
                            .constant_units
                            .checked_sub(units.len())
                            .ok_or(Rejection::SizeLimit)?;
                    }
                    value.ty()
                }
                Operation::Not(value) => {
                    require(&types, *value, Type::Bool)?;
                    Type::Bool
                }
                Operation::IntArithmetic(_, left, right) => {
                    require(&types, *left, Type::Int)?;
                    require(&types, *right, Type::Int)?;
                    Type::Int
                }
                Operation::NumberArithmetic(_, left, right) => {
                    require(&types, *left, Type::Number)?;
                    require(&types, *right, Type::Number)?;
                    Type::Number
                }
                Operation::IntCompare(_, left, right) => {
                    require(&types, *left, Type::Int)?;
                    require(&types, *right, Type::Int)?;
                    Type::Bool
                }
                Operation::NumberCompare(_, left, right) => {
                    require(&types, *left, Type::Number)?;
                    require(&types, *right, Type::Number)?;
                    Type::Bool
                }
                Operation::StringLength(value) => {
                    require(&types, *value, Type::String)?;
                    Type::Int
                }
                Operation::StringReplace {
                    source,
                    needle,
                    replacement,
                    ..
                } => {
                    for operand in [source, needle, replacement] {
                        require(&types, *operand, Type::String)?;
                    }
                    Type::String
                }
                Operation::Loop { initial, body } => {
                    self.loop_arguments(&types, initial, &body.parameters)?;
                    self.block(
                        body,
                        None,
                        Some(LoopTarget {
                            parameters: &body.parameters,
                            result: instruction.result,
                        }),
                        depth + 1,
                    )?;
                    instruction.result
                }
                Operation::Call {
                    function,
                    arguments,
                } => {
                    let callee = self
                        .functions
                        .get(usize::from(function.0))
                        .ok_or(Rejection::UnresolvedFunction)?;
                    if arguments.len() != callee.parameters.len() {
                        return Err(Rejection::CallSignature);
                    }
                    if arguments.len() > MAX_SLOTS {
                        return Err(Rejection::SizeLimit);
                    }
                    self.spend(arguments.len())?;
                    for (&value, &parameter) in arguments.iter().zip(&callee.parameters) {
                        require(&types, value, parameter)?;
                    }
                    callee.result
                }
                Operation::If { condition, yes, no } => {
                    require(&types, *condition, Type::Bool)?;
                    self.arm(yes, &types, instruction.result, loop_target, depth + 1)?;
                    self.arm(no, &types, instruction.result, loop_target, depth + 1)?;
                    instruction.result
                }
            };
            if instruction.result != result {
                return Err(Rejection::ResultType);
            }
            types.push(result);
        }
        match &block.exit {
            Exit::Yield(value) => require(&types, *value, yielded.ok_or(Rejection::InvalidExit)?),
            Exit::Return(value) => require(&types, *value, self.result),
            Exit::Fault(reason) => require(&types, *reason, Type::String),
            Exit::Break(value) => require(
                &types,
                *value,
                loop_target.ok_or(Rejection::InvalidExit)?.result,
            ),
            Exit::Continue(arguments) => self.loop_arguments(
                &types,
                arguments,
                loop_target.ok_or(Rejection::InvalidExit)?.parameters,
            ),
        }
    }

    fn loop_arguments(
        &mut self,
        outer: &[Type],
        arguments: &[ValueId],
        parameters: &[Type],
    ) -> Result<(), Rejection> {
        if arguments.len() != parameters.len() {
            return Err(Rejection::LoopSignature);
        }
        if arguments.len() > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        self.spend(arguments.len())?;
        for (&value, &parameter) in arguments.iter().zip(parameters) {
            require(outer, value, parameter)?;
        }
        Ok(())
    }

    fn arm(
        &mut self,
        arm: &Arm,
        outer: &[Type],
        yielded: Type,
        loop_target: Option<LoopTarget<'_>>,
        depth: usize,
    ) -> Result<(), Rejection> {
        if arm.arguments.len() != arm.body.parameters.len() {
            return Err(Rejection::BranchSignature);
        }
        if arm.arguments.len() > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        self.spend(arm.arguments.len())?;
        for (&value, &ty) in arm.arguments.iter().zip(&arm.body.parameters) {
            let found = outer
                .get(usize::from(value.0))
                .ok_or(Rejection::UndefinedValue)?;
            if *found != ty {
                return Err(Rejection::BranchSignature);
            }
        }
        self.block(&arm.body, Some(yielded), loop_target, depth)
    }
}

fn require(types: &[Type], index: ValueId, expected: Type) -> Result<(), Rejection> {
    if *types
        .get(usize::from(index.0))
        .ok_or(Rejection::UndefinedValue)?
        != expected
    {
        return Err(Rejection::OperandType);
    }
    Ok(())
}

/// A plan's identity and bundle from the space's retained source records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlanSource {
    pub lineage: commonfabric_core_ir::plan::LineageId,
    pub plan_hash: commonfabric_core_ir::plan::PlanHash,
    pub bundle_hash: [u8; 32],
}

impl PlanSource {
    /// Takes lineage and executable identity from the checked plan.
    pub fn new(plan: &VerifiedPlan<'_>, bundle_hash: [u8; 32]) -> Self {
        Self {
            lineage: plan.header.lineage,
            plan_hash: plan.hash(),
            bundle_hash,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::function::{Arithmetic, Instruction};

    fn fixture() -> Function {
        let arm = |op| {
            Box::new(Arm {
                arguments: vec![ValueId(1), ValueId(2)],
                body: Block {
                    parameters: vec![Type::Int, Type::Int],
                    instructions: vec![Instruction {
                        result: Type::Int,
                        operation: Operation::IntArithmetic(op, ValueId(0), ValueId(1)),
                    }],
                    exit: Exit::Yield(ValueId(2)),
                },
            })
        };
        let parameters = vec![Type::Bool, Type::Int, Type::Int];
        Function {
            parameters: parameters.clone(),
            result: Type::Int,
            body: Block {
                parameters,
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::If {
                        condition: ValueId(0),
                        yes: arm(Arithmetic::Add),
                        no: arm(Arithmetic::Subtract),
                    },
                }],
                exit: Exit::Return(ValueId(3)),
            },
        }
    }

    fn reject(change: impl FnOnce(&mut Function), expected: Rejection) {
        let mut function = fixture();
        assert!(verify(&function).is_ok());
        change(&mut function);
        assert_eq!(verify(&function).err(), Some(expected));
    }

    #[test]
    fn rejects_one_bad_signature_operand_or_definition_at_a_time() {
        reject(
            |f| f.parameters[1] = Type::Number,
            Rejection::ParameterSignature,
        );
        reject(
            |f| f.body.exit = Exit::Return(ValueId(0)),
            Rejection::OperandType,
        );
        reject(
            |f| f.body.exit = Exit::Return(ValueId(4)),
            Rejection::UndefinedValue,
        );
        reject(
            |f| f.body.exit = Exit::Yield(ValueId(3)),
            Rejection::InvalidExit,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::Int,
                    operation: Operation::Constant(Value::Bool(false)),
                })
            },
            Rejection::ResultType,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::Number,
                    operation: Operation::Constant(Value::Number(0x7ff8_0000_0000_0001)),
                })
            },
            Rejection::NonCanonicalNumber,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::String,
                    operation: Operation::Constant(Value::String(vec![0; MAX_STRING_UNITS + 1])),
                })
            },
            Rejection::SizeLimit,
        );
    }

    #[test]
    fn checks_both_arms_and_rejects_forward_reads() {
        let change_no = |f: &mut Function, change: fn(&mut Arm)| {
            let Operation::If { no, .. } = &mut f.body.instructions[0].operation else {
                unreachable!()
            };
            change(no);
        };
        reject(
            |f| {
                change_no(f, |no| {
                    no.arguments.pop();
                })
            },
            Rejection::BranchSignature,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.arguments[1] = ValueId(0);
                })
            },
            Rejection::BranchSignature,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(2));
                })
            },
            Rejection::UndefinedValue,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(3));
                })
            },
            Rejection::UndefinedValue,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::NumberArithmetic(Arithmetic::Add, ValueId(0), ValueId(1));
                })
            },
            Rejection::OperandType,
        );
        reject(
            |f| {
                f.body.instructions[0].result = Type::Bool;
            },
            Rejection::OperandType,
        );
    }

    #[test]
    fn bounds_structured_nesting_before_descending() {
        fn nested(depth: usize) -> Block {
            let parameters = vec![Type::Bool, Type::Int];
            if depth == 0 {
                return Block {
                    parameters,
                    instructions: vec![],
                    exit: Exit::Return(ValueId(1)),
                };
            }
            Block {
                parameters: parameters.clone(),
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::If {
                        condition: ValueId(0),
                        yes: Box::new(Arm {
                            arguments: vec![ValueId(0), ValueId(1)],
                            body: nested(depth - 1),
                        }),
                        no: Box::new(Arm {
                            arguments: vec![ValueId(1)],
                            body: Block {
                                parameters: vec![Type::Int],
                                instructions: vec![],
                                exit: Exit::Yield(ValueId(0)),
                            },
                        }),
                    },
                }],
                exit: Exit::Return(ValueId(2)),
            }
        }
        let fixture = |depth| Function {
            parameters: vec![Type::Bool, Type::Int],
            result: Type::Int,
            body: nested(depth),
        };
        assert!(verify(&fixture(MAX_DEPTH)).is_ok());
        let deepest = Program {
            functions: vec![fixture(MAX_DEPTH)],
        };
        let image = commonfabric_core_ir::function::codec::encode(&deepest).unwrap();
        assert!(InstalledProgram::install(&image).is_ok());
        let too_deep = Program {
            functions: vec![fixture(MAX_DEPTH + 1)],
        };
        assert!(commonfabric_core_ir::function::codec::encode(&too_deep).is_err());
        assert_eq!(
            verify(&fixture(MAX_DEPTH + 1)).err(),
            Some(Rejection::BlockDepth)
        );
    }
}

#[cfg(test)]
mod call_tests {
    use super::*;
    use commonfabric_core_ir::function::Instruction;

    fn module(callee: FunctionId, arguments: Vec<ValueId>, signature: Type) -> Program {
        Program {
            functions: vec![
                Function {
                    parameters: vec![Type::Int],
                    result: Type::Int,
                    body: Block {
                        parameters: vec![Type::Int],
                        instructions: vec![Instruction {
                            result: Type::Int,
                            operation: Operation::Call {
                                function: callee,
                                arguments,
                            },
                        }],
                        exit: Exit::Return(ValueId(1)),
                    },
                },
                Function {
                    parameters: vec![signature],
                    result: signature,
                    body: Block {
                        parameters: vec![signature],
                        instructions: vec![],
                        exit: Exit::Return(ValueId(0)),
                    },
                },
            ],
        }
    }

    #[test]
    fn resolves_and_checks_static_calls_in_their_own_module() {
        let program = module(FunctionId(1), vec![ValueId(0)], Type::Int);
        assert!(verify_program(&program).is_ok());
        assert_eq!(
            verify(&program.functions[0]).err(),
            Some(Rejection::UnresolvedFunction)
        );
        for (callee, args, ty, check) in [
            (
                FunctionId(2),
                vec![ValueId(0)],
                Type::Int,
                Rejection::UnresolvedFunction,
            ),
            (FunctionId(1), vec![], Type::Int, Rejection::CallSignature),
            (
                FunctionId(1),
                vec![ValueId(1)],
                Type::Int,
                Rejection::UndefinedValue,
            ),
            (
                FunctionId(1),
                vec![ValueId(0)],
                Type::Number,
                Rejection::OperandType,
            ),
        ] {
            assert_eq!(verify_program(&module(callee, args, ty)).err(), Some(check));
        }
    }
}

#[cfg(test)]
mod loop_tests {
    use super::*;
    use commonfabric_core_ir::function::Instruction;

    fn loop_body(initial: Vec<ValueId>, body_exit: Exit) -> Function {
        Function {
            parameters: vec![Type::Int],
            result: Type::Int,
            body: Block {
                parameters: vec![Type::Int],
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::Loop {
                        initial,
                        body: Box::new(Block {
                            parameters: vec![Type::Int],
                            instructions: vec![],
                            exit: body_exit,
                        }),
                    },
                }],
                exit: Exit::Return(ValueId(1)),
            },
        }
    }

    #[test]
    fn checks_loop_entry_back_edge_and_exit() {
        let good = loop_body(vec![ValueId(0)], Exit::Break(ValueId(0)));
        assert!(verify(&good).is_ok());
        assert_eq!(
            verify(&loop_body(vec![], Exit::Break(ValueId(0)))).err(),
            Some(Rejection::LoopSignature)
        );
        assert_eq!(
            verify(&loop_body(vec![ValueId(0)], Exit::Continue(vec![]))).err(),
            Some(Rejection::LoopSignature)
        );
        assert_eq!(
            verify(&loop_body(
                vec![ValueId(0)],
                Exit::Continue(vec![ValueId(1)])
            ))
            .err(),
            Some(Rejection::UndefinedValue)
        );
        assert_eq!(
            verify(&loop_body(vec![ValueId(0)], Exit::Yield(ValueId(0)))).err(),
            Some(Rejection::InvalidExit)
        );
        let mut invalid = good;
        invalid.body.exit = Exit::Continue(vec![ValueId(0)]);
        assert_eq!(verify(&invalid).err(), Some(Rejection::InvalidExit));
    }
}
