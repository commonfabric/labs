//! Projects the pure scalar execution profile onto the installed verifier API.

use std::collections::BTreeSet;

use commonfabric_core_ir::{function as scalar, plan as ir};

use super::{Error, Result, SCALAR_PROFILE};

/// Checks the profile and projects all functions before any handle is issued.
/// Signature, operand, control-flow, and call checks run in `verify`.
pub(super) fn project(plan: &ir::ExecutablePlan) -> Result<Vec<u8>> {
    if plan.header.language_version != 1 || plan.header.execution_profile != SCALAR_PROFILE {
        return Err(Error::Plan("execution profile"));
    }
    if !plan.relations.is_empty()
        || !plan.inputs.is_empty()
        || !plan.queries.is_empty()
        || !plan.views.is_empty()
        || !plan.handlers.is_empty()
        || !plan.rules.is_empty()
        || !plan.effects.is_empty()
        || !plan.templates.is_empty()
        || !plan.sub_plans.is_empty()
        || !plan.policies.is_empty()
        || !plan.labels.is_empty()
        || plan.interface != ir::InterfaceDef::default()
    {
        return Err(Error::Plan("sections outside the pure scalar profile"));
    }
    if plan.functions.len() > 1_024 || plan.types.len() > 1_024 || plan.constants.len() > 1_024 {
        return Err(Error::Limit);
    }
    let mut projection = Projection {
        types: &plan.types,
        constants: Vec::new(),
        constant_units: 1_048_576,
        remaining_slots: 65_536,
    };
    for ty in &plan.types {
        match ty {
            ir::TypeDef::Signature { parameters, result } => {
                projection.types(parameters)?;
                projection.ty(*result)?;
            }
            ty => {
                scalar_type(ty)?;
            }
        }
    }
    for constant in &plan.constants {
        let ir::Constant::Value { ty, value } = constant else {
            return Err(Error::Plan("constant outside the pure scalar profile"));
        };
        let value = literal(value)?;
        if projection.ty(*ty)? != value.ty() {
            return Err(Error::Plan("constant type"));
        }
        commonfabric_core_verify::verify_value(&value).map_err(Error::Verify)?;
        projection.constants.push(value);
    }

    let functions = plan
        .functions
        .iter()
        .map(|func| projection.function(func))
        .collect::<Result<_>>()?;
    scalar::codec::encode(&scalar::Program { functions }).map_err(|_| Error::Limit)
}

struct Projection<'a> {
    types: &'a [ir::TypeDef],
    constants: Vec<scalar::Value>,
    constant_units: usize,
    remaining_slots: usize,
}

#[derive(Clone, Copy)]
enum BlockKind {
    Root,
    Arm,
    Loop,
}

impl Projection<'_> {
    fn function(&mut self, function: &ir::Function) -> Result<scalar::Function> {
        if function.kind != ir::FunctionKind::Pure
            || !function.locals.is_empty()
            || function.effects != ir::EffectSummary::default()
            || function.result_label != ir::LabelExpr::Dynamic
        {
            return Err(Error::Plan(
                "function declaration outside the pure scalar profile",
            ));
        }
        let Some(ir::TypeDef::Signature { parameters, result }) =
            self.types.get(function.signature.0 as usize)
        else {
            return Err(Error::Plan("function signature"));
        };
        if function.body.result.is_some() {
            return Err(Error::Plan("root block result"));
        }
        let parameters = self.types(parameters)?;
        let result = self.ty(*result)?;
        let mut calls = BTreeSet::new();
        let body = self.block(&function.body, BlockKind::Root, 0, &mut calls)?;
        if calls != function.calls {
            return Err(Error::Plan("declared calls"));
        }
        Ok(scalar::Function {
            parameters,
            result,
            body,
        })
    }

    fn ty(&self, id: ir::TypeId) -> Result<scalar::Type> {
        scalar_type(
            self.types
                .get(id.0 as usize)
                .ok_or(Error::Plan("unresolved type"))?,
        )
    }

    fn types(&self, ids: &[ir::TypeId]) -> Result<Vec<scalar::Type>> {
        if ids.len() > 1_024 {
            return Err(Error::Limit);
        }
        ids.iter().map(|&id| self.ty(id)).collect()
    }

    fn block(
        &mut self,
        block: &ir::Block,
        kind: BlockKind,
        depth: usize,
        calls: &mut BTreeSet<ir::FunctionId>,
    ) -> Result<scalar::Block> {
        let slots = block.parameters.len() + block.instructions.len();
        if depth > 32 || slots > 1_024 {
            return Err(Error::Limit);
        }
        self.remaining_slots = self
            .remaining_slots
            .checked_sub(slots + 1)
            .ok_or(Error::Limit)?;
        let parameters = self.types(&block.parameters)?;
        let mut instructions = Vec::with_capacity(block.instructions.len());
        for instruction in &block.instructions {
            let result = self.ty(instruction
                .result
                .ok_or(Error::Plan("scalar instruction result"))?)?;
            let operation = self.operation(&instruction.operation, result, depth, calls)?;
            instructions.push(scalar::Instruction { result, operation });
        }
        let exit = match &block.exit {
            ir::Exit::Return { value: Some(value) } => scalar::Exit::Return(slot(*value)?),
            ir::Exit::Yield { value: Some(value) } => scalar::Exit::Yield(slot(*value)?),
            ir::Exit::Fault { reason } => scalar::Exit::Fault(slot(*reason)?),
            ir::Exit::Branch { target } if target.depth == 0 => {
                match (kind, &target.kind, target.arguments.as_slice()) {
                    (BlockKind::Arm, ir::BranchKind::Leave, [value]) => {
                        scalar::Exit::Yield(slot(*value)?)
                    }
                    (BlockKind::Loop, ir::BranchKind::Leave, [value]) => {
                        scalar::Exit::Break(slot(*value)?)
                    }
                    (BlockKind::Loop, ir::BranchKind::Continue, args) => {
                        scalar::Exit::Continue(arguments(args)?)
                    }
                    _ => return Err(Error::Plan("branch outside the pure scalar profile")),
                }
            }
            _ => return Err(Error::Plan("exit outside the pure scalar profile")),
        };
        Ok(scalar::Block {
            parameters,
            instructions,
            exit,
        })
    }

    fn operation(
        &mut self,
        op: &ir::Operation,
        result: scalar::Type,
        depth: usize,
        calls: &mut BTreeSet<ir::FunctionId>,
    ) -> Result<scalar::Operation> {
        use scalar::Operation as Out;
        Ok(match op {
            ir::Operation::Constant { constant } => {
                let value = self
                    .constants
                    .get(constant.0 as usize)
                    .ok_or(Error::Plan("unresolved constant"))?;
                if let scalar::Value::String(units) = value {
                    self.constant_units = self
                        .constant_units
                        .checked_sub(units.len())
                        .ok_or(Error::Limit)?;
                }
                Out::Constant(value.clone())
            }
            ir::Operation::Not { value } => Out::Not(slot(*value)?),
            ir::Operation::IntArithmetic { op, left, right } => {
                Out::IntArithmetic(arithmetic(op)?, slot(*left)?, slot(*right)?)
            }
            ir::Operation::NumberArithmetic { op, left, right } => {
                Out::NumberArithmetic(arithmetic(op)?, slot(*left)?, slot(*right)?)
            }
            ir::Operation::IntCompare { op, left, right } => {
                Out::IntCompare(comparison(op), slot(*left)?, slot(*right)?)
            }
            ir::Operation::NumberCompare { op, left, right } => {
                Out::NumberCompare(comparison(op), slot(*left)?, slot(*right)?)
            }
            ir::Operation::Call {
                function,
                arguments: args,
            } => {
                calls.insert(*function);
                Out::Call {
                    function: scalar::FunctionId(
                        function
                            .0
                            .try_into()
                            .map_err(|_| Error::Plan("function index"))?,
                    ),
                    arguments: arguments(args)?,
                }
            }
            ir::Operation::If { condition, yes, no } => {
                let mut arm = |arm: &ir::Arm| {
                    self.check_result(&arm.body, result)?;
                    Ok(Box::new(scalar::Arm {
                        arguments: arguments(&arm.arguments)?,
                        body: self.block(&arm.body, BlockKind::Arm, depth + 1, calls)?,
                    }))
                };
                Out::If {
                    condition: slot(*condition)?,
                    yes: arm(yes)?,
                    no: arm(no)?,
                }
            }
            ir::Operation::Loop { initial, body } => {
                self.check_result(body, result)?;
                Out::Loop {
                    initial: arguments(initial)?,
                    body: Box::new(self.block(body, BlockKind::Loop, depth + 1, calls)?),
                }
            }
            _ => return Err(Error::Plan("operation outside the pure scalar profile")),
        })
    }

    fn check_result(&self, block: &ir::Block, result: scalar::Type) -> Result<()> {
        if block.result.map(|ty| self.ty(ty)).transpose()? != Some(result) {
            return Err(Error::Plan("nested block result"));
        }
        Ok(())
    }
}

fn slot(id: ir::ValueId) -> Result<scalar::ValueId> {
    Ok(scalar::ValueId(
        id.0.try_into().map_err(|_| Error::Plan("value index"))?,
    ))
}

fn arguments(values: &[ir::ValueId]) -> Result<Vec<scalar::ValueId>> {
    if values.len() > 1_024 {
        return Err(Error::Limit);
    }
    values.iter().map(|&id| slot(id)).collect()
}

fn scalar_type(ty: &ir::TypeDef) -> Result<scalar::Type> {
    Ok(match ty {
        ir::TypeDef::Unit => scalar::Type::Unit,
        ir::TypeDef::Bool => scalar::Type::Bool,
        ir::TypeDef::Int => scalar::Type::Int,
        ir::TypeDef::Number => scalar::Type::Number,
        ir::TypeDef::String => scalar::Type::String,
        _ => return Err(Error::Plan("type outside the pure scalar profile")),
    })
}

fn literal(value: &ir::Literal) -> Result<scalar::Value> {
    Ok(match value {
        ir::Literal::Unit => scalar::Value::Unit,
        ir::Literal::Bool { value } => scalar::Value::Bool(*value),
        ir::Literal::Int { value } => scalar::Value::Int(*value),
        ir::Literal::Number { value } => scalar::Value::Number(value.bits()),
        ir::Literal::String { value } => scalar::Value::String(value.to_utf16()),
        _ => return Err(Error::Plan("literal outside the pure scalar profile")),
    })
}

fn arithmetic(op: &ir::Arithmetic) -> Result<scalar::Arithmetic> {
    Ok(match op {
        ir::Arithmetic::Add => scalar::Arithmetic::Add,
        ir::Arithmetic::Subtract => scalar::Arithmetic::Subtract,
        ir::Arithmetic::Multiply => scalar::Arithmetic::Multiply,
        ir::Arithmetic::Divide => scalar::Arithmetic::Divide,
        ir::Arithmetic::Remainder => scalar::Arithmetic::Remainder,
        ir::Arithmetic::Power => return Err(Error::Plan("power outside the pure scalar profile")),
    })
}

fn comparison(op: &ir::Comparison) -> scalar::Comparison {
    match op {
        ir::Comparison::Equal => scalar::Comparison::Equal,
        ir::Comparison::NotEqual => scalar::Comparison::NotEqual,
        ir::Comparison::Less => scalar::Comparison::Less,
        ir::Comparison::LessEqual => scalar::Comparison::LessEqual,
        ir::Comparison::Greater => scalar::Comparison::Greater,
        ir::Comparison::GreaterEqual => scalar::Comparison::GreaterEqual,
    }
}
