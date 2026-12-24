//! Lowers the use of `Date` and `Temporal` to calls of `dates.ts`.

use std::rc::Rc;

use super::*;
use crate::{
    frontend::{DATES, Origin},
    types::DateUse,
};

/// A function of `dates.ts` in the plan.
#[derive(Clone, Copy)]
pub(super) struct SharedDate {
    pub(super) function: FunctionId,
    result: TypeId,
    /// Whether the function can throw, depending on its arguments.
    decides: bool,
}

impl<'a> Lower<'a, '_> {
    /// Lowers a call that the checker assigned to `dates.ts`.
    pub(super) fn date_call(&mut self, f: &mut Frame, span: Span) -> Result<Option<Value>> {
        let Some(date) = self.date_use(f, span) else {
            return Ok(None);
        };
        let mut values = vec![];
        for (i, parameter) in date.parameters.iter().enumerate() {
            let ty = self.scalar(parameter)?;
            values.push(match date.arguments.get(i) {
                Some(argument) if matches!(parameter, Ty::Record(_)) => {
                    self.duration(f, argument, ty)?
                }
                Some(argument) => self.expected(f, argument, ty)?,
                None => f.push(ty, Operation::OptionalNone, Trace::new()),
            });
        }
        // A sort needs only the sign, and an index has the order of a difference.
        if self.ordering == Some((f.file.clone(), span))
            && date.function.ends_with("_compare")
            && let [one, two] = values.as_slice()
            && self.plan.types[one.ty.0 as usize] == TypeDef::Number
        {
            let trace = one.trace.iter().chain(&two.trace).cloned().collect();
            let operation = Operation::NumberArithmetic {
                op: Arithmetic::Subtract,
                left: one.id,
                right: two.id,
            };
            return Ok(Some(f.push(one.ty, operation, trace)));
        }
        self.date_function(f, span, &date, values).map(Some)
    }

    /// Reads a property that `dates.ts` computes.
    pub(super) fn date_property(
        &mut self,
        f: &mut Frame,
        value: &Value,
        span: Span,
    ) -> Result<Option<Value>> {
        let Some(date) = self.date_use(f, span) else {
            return Ok(None);
        };
        self.date_function(f, span, &date, vec![value.clone()])
            .map(Some)
    }

    fn date_use(&self, f: &Frame, span: Span) -> Option<DateUse<'a>> {
        let key = (f.file.clone(), span.start, span.end);
        self.graph.facts.dates.get(&key).cloned()
    }

    /// Gives a duration every unit, because `dates.ts` has one type for all.
    fn duration(
        &mut self,
        f: &mut Frame,
        argument: &'a Expression<'a>,
        ty: TypeId,
    ) -> Result<Value> {
        let inner = argument.get_inner_expression();
        if matches!(inner, Expression::ObjectExpression(_)) {
            return self.expected(f, argument, ty);
        }
        let given = self.expr(f, argument)?;
        if given.ty == ty {
            return Ok(given);
        }
        let given = self.present(f, given)?;
        // A stored row can be the duration too.
        let checked = self.graph.checked(&f.file, inner.span())?.present();
        let names = checked.fields().ok_or_else(|| f.fail("invalid duration"))?;
        let number = self.ty(TypeDef::Number);
        let optional = self.optional(number);
        let mut units = vec![];
        for unit in self.names[&ty].clone() {
            units.push(if names.contains_key(&unit) {
                let value = self.held_member(f, given.clone(), &unit, inner.span())?;
                self.convert_value(f, value, optional)?
            } else {
                f.push(optional, Operation::OptionalNone, Trace::new())
            });
        }
        Ok(self.value_record(f, ty, &units))
    }

    /// Calls a function of `dates.ts`. Its result comes from its arguments
    /// alone, so every call of the plan can use the same function.
    fn date_function(
        &mut self,
        f: &mut Frame,
        span: Span,
        date: &DateUse<'a>,
        values: Vec<Value>,
    ) -> Result<Value> {
        let key = (
            date.function.clone(),
            values.iter().map(|value| value.ty).collect::<Vec<_>>(),
        );
        let shared = match self.dates.get(&key) {
            Some(shared) => *shared,
            None => {
                let shared = self.shared_date(f, span, date, &key.1)?;
                self.dates.insert(key, shared);
                shared
            }
        };
        let trace: Trace = values
            .iter()
            .flat_map(|value| value.trace.iter().cloned())
            .collect();
        self.graph
            .budget
            .charge(&f.file, 16 + flow::TRACE_ENTRY_WORK * trace.len())?;
        // What runs after a function that can throw depends on its arguments.
        if shared.decides && f.in_turn {
            f.branch.extend(trace.iter().cloned());
        }
        let call = Operation::Call {
            function: shared.function,
            arguments: values.iter().map(|value| value.id).collect(),
        };
        let mut value = f.push(shared.result, call, trace);
        if !matches!(
            self.plan.types[shared.result.0 as usize],
            TypeDef::Number | TypeDef::String | TypeDef::Bool
        ) {
            value = value.with_allocations(f.fresh_allocation());
        }
        let ty = self.scalar(&date.result)?;
        self.convert_value(f, value, ty)
    }

    fn shared_date(
        &mut self,
        f: &Frame,
        span: Span,
        date: &DateUse<'a>,
        types: &[TypeId],
    ) -> Result<SharedDate> {
        let Some(Origin::Local(module, symbol)) =
            self.graph.exports[DATES].names.get(&date.function)
        else {
            return Err(f.fail("missing date function"));
        };
        let key = (module.clone(), *symbol);
        let body = self
            .graph
            .helper(&key)
            .ok_or_else(|| f.fail("missing date function body"))?;
        // No caller owns the function. A read in the place of the arguments
        // shows whether the function's end depends on them.
        let argument = Rc::new(crate::flow::Influence {
            file: module.clone(),
            start: 0,
            length: 0,
            function: 0,
            read: String::new(),
            location: String::new(),
            calls: vec![],
            input: None,
            policy: None,
            dynamic: false,
        });
        let mut caller = Frame::empty(&f.file, f.id, true);
        caller.in_turn = true;
        let values = types
            .iter()
            .map(|&ty| {
                let mut value = caller.param(ty);
                value.trace.insert(argument.clone());
                Binding::Local(value.into())
            })
            .collect();
        let signature = Ty::Function(
            date.parameters.clone().into(),
            date.result.clone().into(),
            crate::types::Effect::PURE,
        );
        let inner = self.helper_frame(&caller, &key, span, &signature)?;
        let value = self
            .invoke_helper(&mut caller, inner, key, body, values, &signature)?
            .ok_or_else(|| f.fail("missing date result"))?;
        let [
            Instruction {
                operation: Operation::Call { function, .. },
                ..
            },
        ] = caller.block.instructions.as_slice()
        else {
            return Err(f.fail("invalid date function"));
        };
        Ok(SharedDate {
            function: *function,
            result: value.ty,
            decides: !caller.branch.is_empty(),
        })
    }
}
