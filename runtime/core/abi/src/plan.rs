//! Projects the pure scalar execution profile onto the installed verifier API.

use std::collections::BTreeSet;

use commonfabric_core_ir::{function as scalar, plan as ir};

use commonfabric_core_verify::{
    InstallError, InstalledProgram, Rejection, verify_program, verify_value,
};
use serde::Serialize;

use super::{SCALAR_PROFILE, wire::Writer};

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Location {
    Section {
        section: &'static str,
    },
    Field {
        section: &'static str,
        field: &'static str,
    },
    Entry {
        section: &'static str,
        index: usize,
    },
    Byte {
        section: &'static str,
        offset: usize,
    },
}

impl Location {
    pub(super) fn section(section: &'static str) -> Self {
        Self::Section { section }
    }

    fn entry(section: &'static str, index: usize) -> Self {
        Self::Entry { section, index }
    }
}

pub(super) struct Refusal {
    code: &'static str,
    detail: RefusalDetail,
}

#[derive(Serialize)]
struct RefusalDetail {
    rule: String,
    location: Location,
}

impl Refusal {
    pub(super) fn new(code: &'static str, rule: impl Into<String>, location: Location) -> Self {
        Self {
            code,
            detail: RefusalDetail {
                rule: rule.into(),
                location,
            },
        }
    }

    pub(super) fn limit(rule: &'static str, location: Location) -> Self {
        Self::new("limit_exceeded", rule, location)
    }

    pub(super) fn decode(error: ir::DecodeError) -> Self {
        let location = match error.rule {
            ir::CodecError::FunctionLocalType(id) => Location::entry("types", id.0 as usize),
            _ => Location::Byte {
                section: "executable",
                offset: error.offset,
            },
        };
        Self::new("invalid_plan", format!("{:?}", error.rule), location)
    }

    pub(super) fn reply(self) -> Vec<u8> {
        let detail =
            serde_json::to_string(&self.detail).expect("install diagnostic is serializable");
        Writer::error(self.code, &detail)
    }
}

enum ProjectionError {
    Rule(&'static str),
    Limit(&'static str),
}

impl ProjectionError {
    fn at(self, location: Location) -> Refusal {
        match self {
            Self::Rule(rule) => Refusal::new("invalid_plan", rule, location),
            Self::Limit(rule) => Refusal::limit(rule, location),
        }
    }
}

type Result<T> = std::result::Result<T, ProjectionError>;

/// Checks the language version and profile, then projects the canonical function table.
pub(super) fn project(plan: &ir::ExecutablePlan) -> std::result::Result<scalar::Program, Refusal> {
    if plan.header.language_version != 1 {
        return Err(Refusal::new(
            "invalid_plan",
            "language version",
            Location::Field {
                section: "header",
                field: "language_version",
            },
        ));
    }
    if plan.header.execution_profile != SCALAR_PROFILE {
        return Err(Refusal::new(
            "invalid_plan",
            "execution profile",
            Location::Field {
                section: "header",
                field: "execution_profile",
            },
        ));
    }
    for (section, present) in [
        ("relations", !plan.relations.is_empty()),
        ("inputs", !plan.inputs.is_empty()),
        ("queries", !plan.queries.is_empty()),
        ("views", !plan.views.is_empty()),
        ("handlers", !plan.handlers.is_empty()),
        ("rules", !plan.rules.is_empty()),
        ("effects", !plan.effects.is_empty()),
        ("templates", !plan.templates.is_empty()),
        ("sub_plans", !plan.sub_plans.is_empty()),
        ("policies", !plan.policies.is_empty()),
        ("labels", !plan.labels.is_empty()),
        ("interface", plan.interface != ir::InterfaceDef::default()),
    ] {
        if present {
            return Err(Refusal::new(
                "invalid_plan",
                "section outside the pure scalar profile",
                Location::section(section),
            ));
        }
    }
    for (section, count) in [
        ("types", plan.types.len()),
        ("constants", plan.constants.len()),
        ("functions", plan.functions.len()),
    ] {
        if count > 1_024 {
            return Err(Refusal::limit(
                "section entry limit",
                Location::section(section),
            ));
        }
    }
    let mut projection = Projection {
        types: &plan.types,
        constants: Vec::new(),
        constant_units: 1_048_576,
        remaining_slots: 65_536,
    };
    for (index, ty) in plan.types.iter().enumerate() {
        let check = || match ty {
            ir::TypeDef::Signature { parameters, result } => {
                projection.types(parameters)?;
                projection.ty(*result)?;
                Ok(())
            }
            ty => scalar_type(ty).map(|_| ()),
        };
        check().map_err(|error| error.at(Location::entry("types", index)))?;
    }
    for (index, constant) in plan.constants.iter().enumerate() {
        let value = projection
            .constant(constant)
            .map_err(|error| error.at(Location::entry("constants", index)))?;
        verify_value(&value).map_err(|reason| {
            Refusal::new(
                "verification_failed",
                format!("{reason:?}"),
                Location::entry("constants", index),
            )
        })?;
        projection.constants.push(value);
    }

    let functions = plan
        .functions
        .iter()
        .enumerate()
        .map(|(index, func)| {
            projection
                .function(func)
                .map_err(|error| error.at(Location::entry("functions", index)))
        })
        .collect::<std::result::Result<_, _>>()?;
    Ok(scalar::Program { functions })
}

pub(super) fn encode(program: &scalar::Program) -> std::result::Result<Vec<u8>, Refusal> {
    scalar::codec::encode(program).map_err(|error| {
        Refusal::new(
            "limit_exceeded",
            format!("{error:?}"),
            Location::section("functions"),
        )
    })
}

pub(super) fn verify(
    mut program: scalar::Program,
    bytes: &[u8],
) -> std::result::Result<InstalledProgram, Refusal> {
    InstalledProgram::install(bytes).map_err(|error| match error {
        InstallError::Verification(reason) => {
            let location = rejected_function(&mut program, reason).map_or_else(
                || Location::section("functions"),
                |index| Location::entry("functions", index),
            );
            Refusal::new("verification_failed", format!("{reason:?}"), location)
        }
        InstallError::Encoding(error) => Refusal::new(
            "invalid_encoding",
            format!("{error:?}"),
            Location::section("functions"),
        ),
    })
}

fn rejected_function(program: &mut scalar::Program, reason: Rejection) -> Option<usize> {
    if reason == Rejection::ParameterSignature {
        return program
            .functions
            .iter()
            .position(|function| function.parameters != function.body.parameters);
    }

    // A mismatched body signature stops verification before visiting that body.
    // Keep the call signatures intact so each probe checks the original prefix
    // with the same function table and cumulative budgets.
    let mut start = 0;
    let mut end = program.functions.len();
    while start < end {
        let index = start + (end - start) / 2;
        let function = &mut program.functions[index];
        let mut sentinel = if function.parameters.is_empty() {
            vec![scalar::Type::Unit]
        } else {
            Vec::new()
        };
        std::mem::swap(&mut function.body.parameters, &mut sentinel);
        let rejected = verify_program(program).err() == Some(reason);
        program.functions[index].body.parameters = sentinel;
        if rejected {
            end = index;
        } else {
            start = index + 1;
        }
    }
    start.checked_sub(1)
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
    fn constant(&self, constant: &ir::Constant) -> Result<scalar::Value> {
        let ir::Constant::Value { ty, value } = constant else {
            return Err(ProjectionError::Rule(
                "constant outside the pure scalar profile",
            ));
        };
        let value = literal(value)?;
        if self.ty(*ty)? != value.ty() {
            return Err(ProjectionError::Rule("constant type"));
        }
        Ok(value)
    }

    fn function(&mut self, function: &ir::Function) -> Result<scalar::Function> {
        if function.kind != ir::FunctionKind::Pure
            || !function.locals.is_empty()
            || function.effects != ir::EffectSummary::default()
            || function.result_label != ir::LabelExpr::Dynamic
        {
            return Err(ProjectionError::Rule(
                "function declaration outside the pure scalar profile",
            ));
        }
        let Some(ir::TypeDef::Signature { parameters, result }) =
            self.types.get(function.signature.0 as usize)
        else {
            return Err(ProjectionError::Rule("function signature"));
        };
        if function.body.result.is_some() {
            return Err(ProjectionError::Rule("root block result"));
        }
        let parameters = self.types(parameters)?;
        let result = self.ty(*result)?;
        let mut calls = BTreeSet::new();
        let body = self.block(&function.body, BlockKind::Root, 0, &mut calls)?;
        if calls != function.calls {
            return Err(ProjectionError::Rule("declared calls"));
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
                .ok_or(ProjectionError::Rule("unresolved type"))?,
        )
    }

    fn types(&self, ids: &[ir::TypeId]) -> Result<Vec<scalar::Type>> {
        if ids.len() > 1_024 {
            return Err(ProjectionError::Limit("scalar operand count"));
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
            return Err(ProjectionError::Limit("scalar block limit"));
        }
        self.remaining_slots = self
            .remaining_slots
            .checked_sub(slots + 1)
            .ok_or(ProjectionError::Limit("scalar function table slot limit"))?;
        let parameters = self.types(&block.parameters)?;
        let mut instructions = Vec::with_capacity(block.instructions.len());
        for instruction in &block.instructions {
            let result = self.ty(instruction
                .result
                .ok_or(ProjectionError::Rule("scalar instruction result"))?)?;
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
                    _ => {
                        return Err(ProjectionError::Rule(
                            "branch outside the pure scalar profile",
                        ));
                    }
                }
            }
            _ => {
                return Err(ProjectionError::Rule(
                    "exit outside the pure scalar profile",
                ));
            }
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
                    .ok_or(ProjectionError::Rule("unresolved constant"))?;
                if let scalar::Value::String(units) = value {
                    self.constant_units = self
                        .constant_units
                        .checked_sub(units.len())
                        .ok_or(ProjectionError::Limit("scalar constant text limit"))?;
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
                            .map_err(|_| ProjectionError::Rule("function index"))?,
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
            _ => {
                return Err(ProjectionError::Rule(
                    "operation outside the pure scalar profile",
                ));
            }
        })
    }

    fn check_result(&self, block: &ir::Block, result: scalar::Type) -> Result<()> {
        if block.result.map(|ty| self.ty(ty)).transpose()? != Some(result) {
            return Err(ProjectionError::Rule("nested block result"));
        }
        Ok(())
    }
}

fn slot(id: ir::ValueId) -> Result<scalar::ValueId> {
    Ok(scalar::ValueId(
        id.0.try_into()
            .map_err(|_| ProjectionError::Rule("value index"))?,
    ))
}

fn arguments(values: &[ir::ValueId]) -> Result<Vec<scalar::ValueId>> {
    if values.len() > 1_024 {
        return Err(ProjectionError::Limit("scalar operand count"));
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
        _ => {
            return Err(ProjectionError::Rule(
                "type outside the pure scalar profile",
            ));
        }
    })
}

fn literal(value: &ir::Literal) -> Result<scalar::Value> {
    Ok(match value {
        ir::Literal::Unit => scalar::Value::Unit,
        ir::Literal::Bool { value } => scalar::Value::Bool(*value),
        ir::Literal::Int { value } => scalar::Value::Int(*value),
        ir::Literal::Number { value } => scalar::Value::Number(value.bits()),
        ir::Literal::String { value } => scalar::Value::String(value.to_utf16()),
        _ => {
            return Err(ProjectionError::Rule(
                "literal outside the pure scalar profile",
            ));
        }
    })
}

fn arithmetic(op: &ir::Arithmetic) -> Result<scalar::Arithmetic> {
    Ok(match op {
        ir::Arithmetic::Add => scalar::Arithmetic::Add,
        ir::Arithmetic::Subtract => scalar::Arithmetic::Subtract,
        ir::Arithmetic::Multiply => scalar::Arithmetic::Multiply,
        ir::Arithmetic::Divide => scalar::Arithmetic::Divide,
        ir::Arithmetic::Remainder => scalar::Arithmetic::Remainder,
        ir::Arithmetic::Power => {
            return Err(ProjectionError::Rule(
                "power outside the pure scalar profile",
            ));
        }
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
