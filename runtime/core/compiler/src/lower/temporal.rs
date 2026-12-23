//! Lowers the use of `Date` and `Temporal` to calls of `dates.ts`.

use super::*;
use crate::{
    frontend::{DATES, Origin},
    types::DateUse,
};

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

    fn date_function(
        &mut self,
        f: &mut Frame,
        span: Span,
        date: &DateUse<'a>,
        values: Vec<Value>,
    ) -> Result<Value> {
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
        let inner = self.helper_frame(f, &key, span)?;
        let signature = Ty::Function(
            date.parameters.clone().into(),
            date.result.clone().into(),
            crate::types::Effect::PURE,
        );
        let values = values
            .into_iter()
            .map(|value| Binding::Local(value.into()))
            .collect();
        let value = self
            .invoke_helper(f, inner, key, body, values, &signature)?
            .ok_or_else(|| f.fail("missing date result"))?;
        let ty = self.scalar(&date.result)?;
        self.convert_value(f, value, ty)
    }
}
