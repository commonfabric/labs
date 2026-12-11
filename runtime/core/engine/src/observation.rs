//! A compiled pure control-flow subset with a caller clearance boundary.

use std::sync::Arc;

use commonfabric_core_ir::function::{
    Arm, Block, Exit, FunctionId, Operation, Type, Value, ValueId,
};
use commonfabric_core_kernel::{Confidentiality, Label, Principal, can_access};
use commonfabric_core_oplib::Fuel;
use commonfabric_core_reference::{
    ConfidentialityKernel, InterpretError, LabelKernel, Labeled, Observation, RunFault,
    validate_arguments,
};
use commonfabric_core_verify::{InstallError, InstalledProgram};

#[derive(Debug, Eq, PartialEq)]
pub enum CompileError {
    InvalidModule(InstallError),
    MissingEntry,
    UnsupportedOperation,
}

/// One uniform refusal for any inaccessible scalar result or fault.
#[derive(Debug, Eq, PartialEq)]
pub struct Withheld;

#[derive(Debug, Eq, PartialEq)]
pub struct Delivered {
    pub result: Result<Result<Value, RunFault>, Withheld>,
    pub fuel: Option<u64>,
}

pub struct CompiledObservation {
    input: Vec<Type>,
    result: Type,
    slots: usize,
    tape: Vec<Step>,
}

type Address = usize;
type Slot = usize;
type Carried = Labeled<Arc<Value>, Confidentiality>;

enum Step {
    Charge,
    Constant(Slot, Arc<Value>),
    Bind {
        source: Slot,
        target: Slot,
    },
    Branch {
        test: Slot,
        otherwise: Address,
    },
    Yield {
        source: Slot,
        target: Slot,
        next: Address,
    },
    Return(Slot),
    AssertFault(Slot),
}

impl CompiledObservation {
    /// Decode and verify canonical function bytes before lowering to a tape.
    pub fn compile(bytes: &[u8], entry: FunctionId) -> Result<Self, CompileError> {
        let installed = InstalledProgram::install(bytes).map_err(CompileError::InvalidModule)?;
        let handle = installed.entry(entry).ok_or(CompileError::MissingEntry)?;
        let function = handle.function();
        let mut compiled = Self {
            slots: function.parameters.len(),
            input: function.parameters.clone(),
            result: function.result,
            tape: Vec::new(),
        };
        compiled.lower(&function.body, (0..compiled.slots).collect(), None)?;
        Ok(compiled)
    }

    /// Checks the caller's exact argument and result contract.
    pub fn has_signature(&self, input: &[Type], result: Type) -> bool {
        self.input == input && self.result == result
    }

    fn new_slot(&mut self) -> Slot {
        let result = self.slots;
        self.slots += 1;
        result
    }

    fn lower(
        &mut self,
        body: &Block,
        mut locals: Vec<Slot>,
        yield_target: Option<Slot>,
    ) -> Result<Option<Address>, CompileError> {
        self.tape.push(Step::Charge);
        for instruction in &body.instructions {
            self.tape.push(Step::Charge);
            let target = self.new_slot();
            match &instruction.operation {
                Operation::Constant(value) => self
                    .tape
                    .push(Step::Constant(target, Arc::new(value.clone()))),
                Operation::If { condition, yes, no } => {
                    let test = slot(&locals, *condition);
                    let branch = self.tape.len();
                    self.tape.push(Step::Branch { test, otherwise: 0 });
                    let yes = self.lower_arm(yes, &locals, target)?;
                    let otherwise = self.tape.len();
                    let no = self.lower_arm(no, &locals, target)?;
                    self.tape[branch] = Step::Branch { test, otherwise };
                    let next = self.tape.len();
                    for at in [yes, no].into_iter().flatten() {
                        let Step::Yield { next: jump, .. } = &mut self.tape[at] else {
                            unreachable!("lowered arm yields at its exit");
                        };
                        *jump = next;
                    }
                }
                _ => return Err(CompileError::UnsupportedOperation),
            }
            locals.push(target);
        }
        self.tape.push(Step::Charge);
        let step = match body.exit {
            Exit::Return(id) => Step::Return(slot(&locals, id)),
            Exit::Fault(id) => Step::AssertFault(slot(&locals, id)),
            Exit::Yield(id) => Step::Yield {
                source: slot(&locals, id),
                target: yield_target.ok_or(CompileError::UnsupportedOperation)?,
                next: 0,
            },
            _ => return Err(CompileError::UnsupportedOperation),
        };
        let address = matches!(step, Step::Yield { .. }).then_some(self.tape.len());
        self.tape.push(step);
        Ok(address)
    }

    fn lower_arm(
        &mut self,
        arm: &Arm,
        parent: &[Slot],
        yield_target: Slot,
    ) -> Result<Option<Address>, CompileError> {
        let locals = arm
            .arguments
            .iter()
            .map(|id| {
                let target = self.new_slot();
                self.tape.push(Step::Bind {
                    source: slot(parent, *id),
                    target,
                });
                target
            })
            .collect();
        self.lower(&arm.body, locals, Some(yield_target))
    }

    /// Delivers the observations permitted by a trusted host access context.
    pub fn run_for(
        &self,
        arguments: &[Labeled<Value, Confidentiality>],
        budget: u64,
        principal: &Principal<'_>,
    ) -> Result<Delivered, InterpretError> {
        let observation = self.observe(arguments, budget)?;
        let visible = |confidentiality| {
            can_access(
                principal,
                &Label {
                    confidentiality,
                    integrity: Vec::new(),
                },
            )
        };
        let result = match observation.result {
            Ok(value) if visible(value.label.clone()) => Ok(Ok(value.value)),
            Err(fault) if visible(fault.label.clone()) => Ok(Err(fault.value)),
            _ => Err(Withheld),
        };
        Ok(Delivered {
            result,
            fuel: visible(observation.fuel.label).then_some(observation.fuel.value),
        })
    }

    fn observe(
        &self,
        arguments: &[Labeled<Value, Confidentiality>],
        budget: u64,
    ) -> Result<Observation<Confidentiality>, InterpretError> {
        validate_arguments(&self.input, arguments)?;
        let mut state = Run {
            slots: (0..self.slots).map(|_| None).collect(),
            branch: ConfidentialityKernel.empty(),
            reads: ConfidentialityKernel.empty(),
        };
        for (index, argument) in arguments.iter().enumerate() {
            state.slots[index] = Some(Labeled {
                value: Arc::new(argument.value.clone()),
                label: argument.label.clone(),
            });
        }
        let mut fuel = Fuel::new(budget);
        let mut next = 0;
        let result = loop {
            let step = &self.tape[next];
            next += 1;
            match step {
                Step::Charge => {
                    if fuel.charge(1).is_err() {
                        break Err(Labeled {
                            value: RunFault::FuelExhausted,
                            label: state.branch.clone(),
                        });
                    }
                }
                Step::Constant(target, value) => {
                    state.slots[*target] = Some(Labeled {
                        value: value.clone(),
                        label: state.branch.clone(),
                    })
                }
                Step::Bind { source, target } => {
                    state.slots[*target] = Some(state.read(*source)?);
                }
                Step::Branch { test, otherwise } => {
                    let cell = state.read(*test)?;
                    state.branch = join(&state.branch, &cell.label)?;
                    if *cell.value == Value::Bool(false) {
                        next = *otherwise;
                    }
                }
                Step::Yield {
                    source,
                    target,
                    next: resume,
                } => {
                    state.slots[*target] = Some(state.output(*source)?);
                    next = *resume;
                }
                Step::Return(slot) => {
                    let cell = state.output(*slot)?;
                    break Ok(Labeled {
                        value: cell.value.as_ref().clone(),
                        label: cell.label,
                    });
                }
                Step::AssertFault(slot) => {
                    let cell = state.output(*slot)?;
                    let Value::String(reason) = cell.value.as_ref() else {
                        unreachable!("verified assertion exit takes a string");
                    };
                    break Err(Labeled {
                        value: RunFault::FailedAssertion(reason.clone()),
                        label: cell.label,
                    });
                }
            }
        };
        Ok(Observation {
            result,
            fuel: Labeled {
                value: budget - fuel.remaining(),
                label: join(&state.reads, &state.branch)?,
            },
        })
    }
}

fn slot(locals: &[Slot], id: ValueId) -> Slot {
    locals[usize::from(id.0)]
}

struct Run {
    slots: Vec<Option<Carried>>,
    branch: Confidentiality,
    reads: Confidentiality,
}

impl Run {
    fn read(&mut self, source: Slot) -> Result<Carried, InterpretError> {
        let cell = self.slots[source].as_ref().expect("verified slot");
        self.reads = join(&self.reads, &cell.label)?;
        Ok(Labeled {
            value: cell.value.clone(),
            label: cell.label.clone(),
        })
    }

    fn output(&mut self, source: Slot) -> Result<Carried, InterpretError> {
        let cell = self.read(source)?;
        Ok(Labeled {
            value: cell.value,
            label: join(&self.branch, &cell.label)?,
        })
    }
}

fn join(
    left: &Confidentiality,
    right: &Confidentiality,
) -> Result<Confidentiality, InterpretError> {
    ConfidentialityKernel
        .join(left, right)
        .ok_or(InterpretError::LabelJoin)
}

#[cfg(test)]
mod tests;
