//! Proof that a handler leaves a session field at its default (CLIENT-54).

use super::*;

/// Where a value comes from, as far as the proof follows it.
#[derive(Clone, Copy)]
enum Source {
    Parameter(ParameterId),
    Constant(ConstantId),
    Boolean(bool),
    Unknown,
}

/// The block returns from the handler, so what follows it may not run.
struct Returns;

impl ExecutablePlan {
    /// The parameter for the session field that a handler with this `body`
    /// certainly leaves at its literal default. `flag` gives the event booleans
    /// that the caller knows.
    ///
    /// The server drops a session change. The browser cannot run every handler,
    /// but it can apply a reset that this proof finds.
    pub fn session_reset(
        &self,
        body: &Block,
        flag: &dyn Fn(FieldId) -> Option<bool>,
    ) -> Option<ParameterId> {
        let session = |row: TypeId| {
            self.relations
                .values()
                .filter(move |r| r.row_type == row && r.scope == Scope::PerSession)
        };
        let field = |reference: u32| match self.types
            [body.parameters.get(reference as usize)?.0 as usize]
        {
            TypeDef::Reference {
                kind: RefKind::Writable { row_type, field },
            } => Some((row_type, field)),
            _ => None,
        };
        // A draft can be cleared before the handler increments a durable counter
        // and appends a row. Ignore only straight-line operations that cannot
        // overwrite a session field. A call or branch ends this proof.
        let last = body.instructions.iter().rposition(|i| match i.operation {
            Operation::Constant { .. }
            | Operation::RowGet { .. }
            | Operation::FieldGet { .. }
            | Operation::NumberArithmetic { .. }
            | Operation::Library { .. }
            | Operation::RecordNew { .. } => false,
            Operation::RowCreate { relation, .. } => {
                self.relations[&relation].scope == Scope::PerSession
            }
            Operation::FieldSet { reference, .. } => {
                field(reference.0).is_none_or(|(row, _)| session(row).next().is_some())
            }
            _ => true,
        })?;
        let parameters = (0..body.parameters.len() as u32)
            .map(|i| Source::Parameter(ParameterId(i)))
            .collect();
        let (parameter, constant) = last_assignment(&body.instructions[..=last], parameters, flag)
            .ok()
            .flatten()?;
        let (row, field) = field(parameter.0)?;
        session(row)
            .any(|r| {
                r.fields
                    .get(&field)
                    .is_some_and(|column| column.default == Some(constant))
            })
            .then_some(parameter)
    }
}

/// The literal that the last instruction certainly assigns. This tracks only
/// direct references, literals and known event booleans. An unknown condition
/// can hide an early return, so this checks both branches and never uses a
/// conditional write as proof.
fn last_assignment(
    instructions: &[Instruction],
    mut values: Vec<Source>,
    flag: &dyn Fn(FieldId) -> Option<bool>,
) -> Result<Option<(ParameterId, ConstantId)>, Returns> {
    let mut last = None;
    for i in instructions {
        last = None;
        let source = |id: ValueId| values[id.0 as usize];
        let branch = |arm: &Arm| {
            if matches!(arm.body.exit, Exit::Return { .. }) {
                return Err(Returns);
            }
            let args = arm.arguments.iter().copied().map(source).collect();
            last_assignment(&arm.body.instructions, args, flag)
        };
        let mut result = Source::Unknown;
        match &i.operation {
            Operation::Constant { constant } => result = Source::Constant(*constant),
            Operation::RowGet { row, field }
                if matches!(source(*row), Source::Parameter(ParameterId(0))) =>
            {
                if let Some(known) = flag(*field) {
                    result = Source::Boolean(known);
                }
            }
            Operation::If { condition, yes, no } => {
                if let Source::Boolean(known) = source(*condition) {
                    last = branch(if known { yes } else { no })?;
                } else {
                    branch(yes)?;
                    branch(no)?;
                }
            }
            Operation::Block { arm } => {
                branch(arm)?;
            }
            Operation::Switch { arms, default, .. } => {
                for arm in arms.values().chain(default.as_deref()) {
                    branch(arm)?;
                }
            }
            Operation::Loop { body, .. } => {
                if matches!(body.exit, Exit::Return { .. }) {
                    return Err(Returns);
                }
                // A back edge can replace any loop argument.
                let args = vec![Source::Unknown; body.parameters.len()];
                last_assignment(&body.instructions, args, flag)?;
            }
            Operation::FieldSet { reference, value } => {
                if let (Source::Parameter(param), Source::Constant(id)) =
                    (source(*reference), source(*value))
                {
                    last = Some((param, id));
                }
            }
            _ => {}
        }
        if i.result.is_some() {
            values.push(result);
        }
    }
    Ok(last)
}
