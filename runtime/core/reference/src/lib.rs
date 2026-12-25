//! Interprets verified pure scalar functions and records labeled observations.

#![forbid(unsafe_code)]

use std::rc::Rc;

use commonfabric_core_ir::function::{
    Arithmetic, Arm, Block, Comparison, Exit, FunctionId, Operation, Value, ValueId,
};
use commonfabric_core_oplib::{Fault, Fuel, numeric, text::Text};
use commonfabric_core_verify::{MAX_STRING_UNITS, VerifiedFunction, verify_value};

mod confidentiality;
pub mod plan_exec;
pub mod row_scalars;
pub use confidentiality::ConfidentialityKernel;

const MAX_INPUT_UNITS: usize = 1_048_576;
const MAX_CALL_DEPTH: usize = 16;
const MAX_ACTIVE_BLOCKS: usize = 64;

/// Supplies the empty label and join from a caller's correspondence-checked kernel.
pub trait LabelKernel {
    type Label: Clone;

    fn empty(&self) -> Self::Label;
    fn join(&self, left: &Self::Label, right: &Self::Label) -> Option<Self::Label>;
}

/// A value or observation carrying its policy label.
#[derive(Debug, Eq, PartialEq)]
pub struct Labeled<T, L> {
    pub value: T,
    pub label: L,
}

/// The observable result or fault and fuel budget used by a pure run.
#[derive(Debug, Eq, PartialEq)]
pub struct Observation<L> {
    pub result: Result<Labeled<Value, L>, Labeled<RunFault, L>>,
    pub fuel: Labeled<u64, L>,
}

/// Fixed execution fault codes supported by the pure subset.
#[derive(Debug, Eq, PartialEq)]
pub enum RunFault {
    FuelExhausted,
    CallDepth,
    IntegerOverflow,
    StringLimit,
    DivisionByZero,
    FailedAssertion(Vec<u16>),
}

/// Failure to start a typed run or to obtain a required label join.
#[derive(Debug, Eq, PartialEq)]
pub enum InterpretError {
    InvalidArguments,
    LabelJoin,
}

/// Validates authenticated host scalar arguments before either evaluator runs.
pub fn validate_arguments<L>(
    parameters: &[commonfabric_core_ir::function::Type],
    arguments: &[Labeled<Value, L>],
) -> Result<(), InterpretError> {
    if arguments.len() != parameters.len()
        || arguments
            .iter()
            .zip(parameters)
            .any(|(arg, ty)| arg.value.ty() != *ty || verify_value(&arg.value).is_err())
    {
        return Err(InterpretError::InvalidArguments);
    }
    let total_units = arguments
        .iter()
        .filter_map(|arg| match &arg.value {
            Value::String(units) => Some(units.len()),
            _ => None,
        })
        .sum::<usize>();
    if total_units > MAX_INPUT_UNITS {
        return Err(InterpretError::InvalidArguments);
    }
    Ok(())
}

/// Runs one verified function and returns its observation record.
pub fn interpret<K: LabelKernel>(
    program: &VerifiedFunction<'_>,
    arguments: &[Labeled<Value, K::Label>],
    budget: u64,
    kernel: &K,
) -> Result<Observation<K::Label>, InterpretError> {
    let function = program.function();
    validate_arguments(&function.parameters, arguments)?;
    let arguments = arguments
        .iter()
        .map(|arg| Labeled {
            value: Rc::new(arg.value.clone()),
            label: arg.label.clone(),
        })
        .collect();
    let mut run = Run {
        kernel,
        program,
        call_depth: 0,
        active_blocks: 0,
        fuel: Fuel::new(budget),
        branch: kernel.empty(),
        read_label: kernel.empty(),
    };
    let result = match run.block(&function.body, arguments)? {
        Flow::Returned(value) => Ok(Labeled {
            value: value.value.as_ref().clone(),
            label: value.label,
        }),
        Flow::Fault(fault) => Err(fault),
        Flow::Yielded(_) | Flow::Break(_) | Flow::Continue(_) => {
            unreachable!("verified function exit")
        }
    };
    let fuel_label = run.join(&run.read_label, &run.branch)?;
    Ok(Observation {
        result,
        fuel: Labeled {
            value: budget - run.fuel.remaining(),
            label: fuel_label,
        },
    })
}

type Slot<L> = Labeled<Rc<Value>, L>;
type Values<L> = Vec<Slot<L>>;
type Evaluation<L> = Result<Flow<L>, InterpretError>;

enum Flow<L> {
    Yielded(Slot<L>),
    Returned(Slot<L>),
    Fault(Labeled<RunFault, L>),
    Break(Slot<L>),
    Continue(Values<L>),
}

struct Run<'a, 'module, K: LabelKernel> {
    program: &'a VerifiedFunction<'module>,
    call_depth: usize,
    active_blocks: usize,
    kernel: &'a K,
    fuel: Fuel,
    branch: K::Label,
    read_label: K::Label,
}

impl<K: LabelKernel> Run<'_, '_, K> {
    fn join(&self, left: &K::Label, right: &K::Label) -> Result<K::Label, InterpretError> {
        self.kernel
            .join(left, right)
            .ok_or(InterpretError::LabelJoin)
    }

    fn read<'a>(
        &mut self,
        values: &'a [Slot<K::Label>],
        id: ValueId,
    ) -> Result<&'a Slot<K::Label>, InterpretError> {
        let value = &values[usize::from(id.0)];
        self.read_label = self.join(&self.read_label, &value.label)?;
        Ok(value)
    }

    fn fault(&self, fault: RunFault) -> Flow<K::Label> {
        Flow::Fault(Labeled {
            value: fault,
            label: self.branch.clone(),
        })
    }

    fn block(&mut self, block: &Block, values: Values<K::Label>) -> Evaluation<K::Label> {
        if self.active_blocks >= MAX_ACTIVE_BLOCKS {
            return Ok(self.fault(RunFault::CallDepth));
        }
        self.active_blocks += 1;
        let result = self.enter_block(block, values);
        self.active_blocks -= 1;
        result
    }

    fn enter_block(&mut self, block: &Block, mut values: Values<K::Label>) -> Evaluation<K::Label> {
        if self.fuel.charge(1).is_err() {
            return Ok(self.fault(RunFault::FuelExhausted));
        }
        for instruction in &block.instructions {
            if self.fuel.charge(1).is_err() {
                return Ok(self.fault(RunFault::FuelExhausted));
            }
            match self.operation(&instruction.operation, &values)? {
                Flow::Yielded(value) => values.push(value),
                other => return Ok(other),
            }
        }
        if self.fuel.charge(1).is_err() {
            return Ok(self.fault(RunFault::FuelExhausted));
        }
        let id = match &block.exit {
            Exit::Continue(ids) => return Ok(Flow::Continue(self.arguments(&values, ids)?)),
            Exit::Return(id) | Exit::Yield(id) | Exit::Fault(id) | Exit::Break(id) => *id,
        };
        let value = self.read(&values, id)?;
        let label = self.join(&self.branch, &value.label)?;
        match block.exit {
            Exit::Return(_) => Ok(Flow::Returned(Labeled {
                value: value.value.clone(),
                label,
            })),
            Exit::Yield(_) => Ok(Flow::Yielded(Labeled {
                value: value.value.clone(),
                label,
            })),
            Exit::Break(_) => Ok(Flow::Break(Labeled {
                value: value.value.clone(),
                label,
            })),
            Exit::Continue(_) => unreachable!("continue already returned"),
            Exit::Fault(_) => {
                let Value::String(reason) = value.value.as_ref() else {
                    unreachable!("verified fault type")
                };
                Ok(Flow::Fault(Labeled {
                    value: RunFault::FailedAssertion(reason.clone()),
                    label,
                }))
            }
        }
    }

    fn arguments(
        &mut self,
        values: &[Slot<K::Label>],
        ids: &[ValueId],
    ) -> Result<Values<K::Label>, InterpretError> {
        ids.iter()
            .map(|id| {
                let arg = self.read(values, *id)?;
                Ok(Labeled {
                    value: arg.value.clone(),
                    label: arg.label.clone(),
                })
            })
            .collect()
    }

    fn arm(&mut self, arm: &Arm, values: &[Slot<K::Label>]) -> Evaluation<K::Label> {
        let arguments = self.arguments(values, &arm.arguments)?;
        self.block(&arm.body, arguments)
    }

    fn call(
        &mut self,
        function: FunctionId,
        ids: &[ValueId],
        values: &[Slot<K::Label>],
    ) -> Evaluation<K::Label> {
        if self.fuel.charge(1).is_err() {
            return Ok(self.fault(RunFault::FuelExhausted));
        }
        if self.call_depth >= MAX_CALL_DEPTH {
            return Ok(self.fault(RunFault::CallDepth));
        }
        let callee = self
            .program
            .callee(function)
            .expect("verification resolves every call");
        let arguments = self.arguments(values, ids)?;
        self.call_depth += 1;
        let result = self.block(&callee.body, arguments);
        self.call_depth -= 1;
        match result? {
            Flow::Returned(value) => Ok(Flow::Yielded(value)),
            Flow::Fault(fault) => Ok(Flow::Fault(fault)),
            Flow::Yielded(_) | Flow::Break(_) | Flow::Continue(_) => {
                unreachable!("verified call exit")
            }
        }
    }

    fn run_loop(
        &mut self,
        body: &Block,
        initial: &[ValueId],
        values: &[Slot<K::Label>],
    ) -> Evaluation<K::Label> {
        let mut arguments = self.arguments(values, initial)?;
        loop {
            if self.fuel.charge(1).is_err() {
                return Ok(self.fault(RunFault::FuelExhausted));
            }
            match self.block(body, arguments)? {
                Flow::Continue(next) => arguments = next,
                Flow::Break(value) => return Ok(Flow::Yielded(value)),
                Flow::Yielded(_) => unreachable!("verification requires explicit loop exits"),
                other => return Ok(other),
            }
        }
    }

    fn operation(&mut self, op: &Operation, values: &[Slot<K::Label>]) -> Evaluation<K::Label> {
        match op {
            Operation::Constant(value) => self.result(Ok(value.clone()), self.branch.clone()),
            Operation::Not(id) => {
                let item = self.read(values, *id)?;
                let Value::Bool(value) = item.value.as_ref() else {
                    unreachable!("verified operand type")
                };
                self.result(
                    Ok(Value::Bool(!value)),
                    self.join(&self.branch, &item.label)?,
                )
            }
            Operation::StringLength(id) => {
                let item = self.read(values, *id)?;
                let Value::String(value) = item.value.as_ref() else {
                    unreachable!("verified operand type")
                };
                let label = self.join(&self.branch, &item.label)?;
                // The byte-dependent charge may decide whether later instructions run.
                self.branch = label.clone();
                let text = Text::from_utf16(value);
                let result = text
                    .charge(&mut self.fuel)
                    .map(|()| Value::Int(text.units() as i64))
                    .map_err(fuel_fault);
                self.result(result, label)
            }
            Operation::StringReplace {
                source,
                needle,
                replacement,
                all,
            } => {
                let source = self.read(values, *source)?;
                let needle = self.read(values, *needle)?;
                let replacement = self.read(values, *replacement)?;
                let label = self.operands(source, needle)?;
                let label = self.join(&label, &replacement.label)?;
                // Work and faults depend on matches and may be visible later.
                self.branch = label.clone();
                let text = |item: &Labeled<Rc<Value>, K::Label>| {
                    let Value::String(units) = item.value.as_ref() else {
                        unreachable!("verified operand type")
                    };
                    Text::from_utf16(units)
                };
                let result = text(source)
                    .replace_with_unit_limit(
                        &text(needle),
                        &text(replacement),
                        *all,
                        MAX_STRING_UNITS,
                        &mut self.fuel,
                    )
                    .map_err(|fault| match fault {
                        Fault::Range => RunFault::StringLimit,
                        other => fuel_fault(other),
                    })
                    .map(|text| Value::String(text.to_utf16()));
                self.result(result, label)
            }
            Operation::IntArithmetic(arithmetic, left, right) => {
                let lhs = self.read(values, *left)?;
                let rhs = self.read(values, *right)?;
                let (Value::Int(a), Value::Int(b)) = (lhs.value.as_ref(), rhs.value.as_ref())
                else {
                    unreachable!("verified operands")
                };
                let label = self.operands(lhs, rhs)?;
                // Checked operations can terminate the run based on either operand.
                self.branch = label.clone();
                let result = numeric_op(*arithmetic)
                    .integer(*a, *b, &mut self.fuel)
                    .map(Value::Int)
                    .map_err(|error| match error {
                        Fault::Range
                            if *b == 0
                                && matches!(
                                    arithmetic,
                                    Arithmetic::Divide | Arithmetic::Remainder
                                ) =>
                        {
                            RunFault::DivisionByZero
                        }
                        Fault::Range => RunFault::IntegerOverflow,
                        other => fuel_fault(other),
                    });
                self.result(result, label)
            }
            Operation::NumberArithmetic(arithmetic, left, right) => {
                let lhs = self.read(values, *left)?;
                let rhs = self.read(values, *right)?;
                let (Value::Number(a), Value::Number(b)) = (lhs.value.as_ref(), rhs.value.as_ref())
                else {
                    unreachable!("verified operands")
                };
                let label = self.operands(lhs, rhs)?;
                let result = numeric_op(*arithmetic)
                    .number(f64::from_bits(*a), f64::from_bits(*b), &mut self.fuel)
                    .map(|number| Value::Number(number.to_bits()))
                    .map_err(fuel_fault);
                self.result(result, label)
            }
            Operation::IntCompare(comparison, left, right) => {
                let lhs = self.read(values, *left)?;
                let rhs = self.read(values, *right)?;
                let (Value::Int(a), Value::Int(b)) = (lhs.value.as_ref(), rhs.value.as_ref())
                else {
                    unreachable!("verified operands")
                };
                let label = self.operands(lhs, rhs)?;
                let result = relation(*comparison)
                    .integer(*a, *b, &mut self.fuel)
                    .map(Value::Bool)
                    .map_err(fuel_fault);
                self.result(result, label)
            }
            Operation::NumberCompare(comparison, left, right) => {
                let lhs = self.read(values, *left)?;
                let rhs = self.read(values, *right)?;
                let (Value::Number(a), Value::Number(b)) = (lhs.value.as_ref(), rhs.value.as_ref())
                else {
                    unreachable!("verified operands")
                };
                let label = self.operands(lhs, rhs)?;
                let result = relation(*comparison)
                    .number(f64::from_bits(*a), f64::from_bits(*b), &mut self.fuel)
                    .map(Value::Bool)
                    .map_err(fuel_fault);
                self.result(result, label)
            }
            Operation::Loop { initial, body } => self.run_loop(body, initial, values),
            Operation::Call {
                function,
                arguments,
            } => self.call(*function, arguments, values),
            Operation::If { condition, yes, no } => {
                let condition = self.read(values, *condition)?;
                let Value::Bool(choice) = condition.value.as_ref() else {
                    unreachable!("verified condition")
                };
                self.branch = self.join(&self.branch, &condition.label)?;
                self.arm(if *choice { yes } else { no }, values)
            }
        }
    }

    fn operands(
        &self,
        left: &Slot<K::Label>,
        right: &Slot<K::Label>,
    ) -> Result<K::Label, InterpretError> {
        let pair = self.join(&left.label, &right.label)?;
        self.join(&self.branch, &pair)
    }

    fn result(&self, result: Result<Value, RunFault>, label: K::Label) -> Evaluation<K::Label> {
        Ok(match result {
            Ok(value) => Flow::Yielded(Labeled {
                value: Rc::new(value),
                label,
            }),
            Err(value) => Flow::Fault(Labeled { value, label }),
        })
    }
}

fn fuel_fault(fault: Fault) -> RunFault {
    match fault {
        Fault::Fuel => RunFault::FuelExhausted,
        Fault::Range | Fault::Syntax => {
            unreachable!("the verified operation accepts its scalar inputs")
        }
    }
}

fn numeric_op(operation: Arithmetic) -> numeric::Arithmetic {
    match operation {
        Arithmetic::Add => numeric::Arithmetic::Add,
        Arithmetic::Subtract => numeric::Arithmetic::Subtract,
        Arithmetic::Multiply => numeric::Arithmetic::Multiply,
        Arithmetic::Divide => numeric::Arithmetic::Divide,
        Arithmetic::Remainder => numeric::Arithmetic::Remainder,
    }
}

fn relation(comparison: Comparison) -> numeric::Relation {
    match comparison {
        Comparison::Equal => numeric::Relation::Equal,
        Comparison::NotEqual => numeric::Relation::NotEqual,
        Comparison::Less => numeric::Relation::Less,
        Comparison::LessEqual => numeric::Relation::LessEqual,
        Comparison::Greater => numeric::Relation::Greater,
        Comparison::GreaterEqual => numeric::Relation::GreaterEqual,
    }
}

#[cfg(test)]
mod tests;
