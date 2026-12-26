//! The batch ABI's verified scalar entries. Every lane owns its fuel and labels.
use commonfabric_core_ir::function::*;
use commonfabric_core_kernel::{Confidentiality, join_confidentiality};
use commonfabric_core_oplib::{Fault, Fuel, numeric, text::Text};
use commonfabric_core_verify::{MAX_STRING_UNITS, VerifiedFunction, verify_value};
use std::rc::Rc;

#[derive(Clone)]
pub struct Labeled<T> {
    pub value: T,
    pub label: Confidentiality,
}
pub struct Observation {
    pub result: Result<Labeled<Value>, Labeled<RunFault>>,
    pub fuel: Labeled<u64>,
}
pub enum RunFault {
    FuelExhausted,
    CallDepth,
    IntegerOverflow,
    DivisionByZero,
    StringLimit,
    FailedAssertion(Vec<u16>),
}
pub struct InvalidArguments;

fn join(a: &Confidentiality, b: &Confidentiality) -> Confidentiality {
    let mut result = join_confidentiality(a, b);
    result.sort();
    result.dedup();
    result
}

type Slot = Labeled<Rc<Value>>;
enum Control {
    Return(Slot),
    Yield(Slot),
    Break(Slot),
    Next(Vec<Slot>),
}

struct Lane<'a> {
    entry: &'a VerifiedFunction<'a>,
    fuel: Fuel,
    control: Confidentiality,
    work: Confidentiality,
}

pub fn evaluate(
    entry: &VerifiedFunction<'_>,
    args: &[Labeled<Value>],
    budget: u64,
) -> Result<Observation, InvalidArguments> {
    let def = entry.function();
    let mut units = 0;
    if args.len() != def.parameters.len() {
        return Err(InvalidArguments);
    }
    for (ty, arg) in def.parameters.iter().zip(args) {
        if arg.value.ty() != *ty || verify_value(&arg.value).is_err() {
            return Err(InvalidArguments);
        }
        if let Value::String(s) = &arg.value {
            units += s.len();
            if units > 1_048_576 {
                return Err(InvalidArguments);
            }
        }
    }
    let mut lane = Lane {
        entry,
        fuel: Fuel::new(budget),
        control: vec![],
        work: vec![],
    };
    let inputs = args
        .iter()
        .map(|a| Slot {
            value: Rc::new(a.value.clone()),
            label: a.label.clone(),
        })
        .collect();
    let result = match lane.block(&def.body, inputs, 0, 0) {
        Ok(Control::Return(slot)) => Ok(Labeled {
            value: Rc::unwrap_or_clone(slot.value),
            label: slot.label,
        }),
        Ok(_) => return Err(InvalidArguments),
        Err(fault) => Err(fault),
    };
    Ok(Observation {
        result,
        fuel: Labeled {
            value: budget - lane.fuel.remaining(),
            label: join(&lane.work, &lane.control),
        },
    })
}

impl Lane<'_> {
    fn fault(&self, value: RunFault) -> Labeled<RunFault> {
        Labeled {
            value,
            label: self.control.clone(),
        }
    }
    fn charge(&mut self) -> Result<(), Labeled<RunFault>> {
        self.fuel
            .charge(1)
            .map_err(|_| self.fault(RunFault::FuelExhausted))
    }
    fn load(&mut self, slots: &[Slot], id: ValueId) -> Slot {
        let slot = &slots[id.0 as usize];
        self.work = join(&self.work, &slot.label);
        slot.clone()
    }
    fn inputs(&mut self, slots: &[Slot], ids: &[ValueId]) -> Vec<Slot> {
        ids.iter().map(|id| self.load(slots, *id)).collect()
    }
    fn block(
        &mut self,
        body: &Block,
        mut slots: Vec<Slot>,
        depth: u8,
        calls: u8,
    ) -> Result<Control, Labeled<RunFault>> {
        if depth >= 64 {
            return Err(self.fault(RunFault::CallDepth));
        }
        self.charge()?;
        for instruction in &body.instructions {
            self.charge()?;
            let value = match &instruction.operation {
                Operation::If { condition, yes, no } => {
                    let test = self.load(&slots, *condition);
                    self.control = join(&self.control, &test.label);
                    let arm = if *test.value == Value::Bool(true) {
                        yes
                    } else {
                        no
                    };
                    let args = self.inputs(&slots, &arm.arguments);
                    match self.block(&arm.body, args, depth + 1, calls)? {
                        Control::Yield(v) => v,
                        flow => return Ok(flow),
                    }
                }
                Operation::Call {
                    function,
                    arguments,
                } => {
                    self.charge()?;
                    if calls >= 16 {
                        return Err(self.fault(RunFault::CallDepth));
                    }
                    let callee = self
                        .entry
                        .callee(*function)
                        .ok_or_else(|| self.fault(RunFault::CallDepth))?;
                    let args = self.inputs(&slots, arguments);
                    match self.block(&callee.body, args, depth + 1, calls + 1)? {
                        Control::Return(v) => v,
                        flow => return Ok(flow),
                    }
                }
                Operation::Loop { initial, body } => {
                    let mut state = self.inputs(&slots, initial);
                    loop {
                        self.charge()?;
                        match self.block(body, state, depth + 1, calls)? {
                            Control::Break(v) => break v,
                            Control::Next(next) => state = next,
                            flow => return Ok(flow),
                        }
                    }
                }
                op => self.scalar(op, &slots)?,
            };
            slots.push(value);
        }
        self.charge()?;
        let id = match &body.exit {
            Exit::Continue(ids) => return Ok(Control::Next(self.inputs(&slots, ids))),
            Exit::Yield(v) | Exit::Return(v) | Exit::Break(v) | Exit::Fault(v) => *v,
        };
        let mut slot = self.load(&slots, id);
        slot.label = join(&self.control, &slot.label);
        Ok(match body.exit {
            Exit::Return(_) => Control::Return(slot),
            Exit::Break(_) => Control::Break(slot),
            Exit::Fault(_) => {
                let Value::String(reason) = &*slot.value else {
                    unreachable!("verified assertion")
                };
                return Err(Labeled {
                    value: RunFault::FailedAssertion(reason.clone()),
                    label: slot.label,
                });
            }
            _ => Control::Yield(slot),
        })
    }
    fn scalar(&mut self, op: &Operation, slots: &[Slot]) -> Result<Slot, Labeled<RunFault>> {
        use Operation::*;
        let mut label = self.control.clone();
        let mut operand = |id: &ValueId| {
            let v = self.load(slots, *id);
            label = join(&label, &v.label);
            v.value
        };
        let mut range = RunFault::IntegerOverflow;
        let result = match op {
            Constant(value) => Ok(value.clone()),
            Not(id) => Ok(Value::Bool(*operand(id) == Value::Bool(false))),
            StringLength(id) => {
                let text = text(&operand(id));
                self.control = label.clone();
                text.charge(&mut self.fuel)
                    .map(|()| Value::Int(text.units() as i64))
            }
            StringReplace {
                source,
                needle,
                replacement,
                all,
            } => {
                let (s, n, r) = (
                    text(&operand(source)),
                    text(&operand(needle)),
                    text(&operand(replacement)),
                );
                self.control = label.clone();
                range = RunFault::StringLimit;
                s.replace_with_unit_limit(&n, &r, *all, MAX_STRING_UNITS, &mut self.fuel)
                    .map(|v| Value::String(v.to_utf16()))
            }
            IntArithmetic(_, a, b)
            | NumberArithmetic(_, a, b)
            | IntCompare(_, a, b)
            | NumberCompare(_, a, b) => {
                let (a, b) = (operand(a), operand(b));
                match (op, &*a, &*b) {
                    (IntArithmetic(kind, ..), Value::Int(x), Value::Int(y)) => {
                        self.control = label.clone();
                        if *y == 0 && matches!(kind, Arithmetic::Divide | Arithmetic::Remainder) {
                            range = RunFault::DivisionByZero
                        }
                        numeric_op(*kind)
                            .integer(*x, *y, &mut self.fuel)
                            .map(Value::Int)
                    }
                    (NumberArithmetic(kind, ..), Value::Number(x), Value::Number(y)) => {
                        numeric_op(*kind)
                            .number(f64::from_bits(*x), f64::from_bits(*y), &mut self.fuel)
                            .map(|v| Value::Number(v.to_bits()))
                    }
                    (IntCompare(kind, ..), Value::Int(x), Value::Int(y)) => relation(*kind)
                        .integer(*x, *y, &mut self.fuel)
                        .map(Value::Bool),
                    (NumberCompare(kind, ..), Value::Number(x), Value::Number(y)) => {
                        relation(*kind)
                            .number(f64::from_bits(*x), f64::from_bits(*y), &mut self.fuel)
                            .map(Value::Bool)
                    }
                    _ => unreachable!("verified operand types"),
                }
            }
            _ => unreachable!("structured instructions entered by block"),
        };
        match result {
            Ok(value) => Ok(Slot {
                value: Rc::new(value),
                label,
            }),
            Err(error) => Err(Labeled {
                value: if error == Fault::Fuel {
                    RunFault::FuelExhausted
                } else {
                    range
                },
                label,
            }),
        }
    }
}
fn text(value: &Value) -> Text {
    let Value::String(units) = value else {
        unreachable!("verified text")
    };
    Text::from_utf16(units)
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
