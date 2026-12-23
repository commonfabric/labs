//! The time buckets that derived values read with `time` (LANG-47).

use super::*;

/// The seconds of a day. A period divides a day evenly, so that each day has
/// the same periods.
const DAY: u64 = 86_400;

/// Returns the name in the context of a frame for the start of the current
/// period of `seconds`.
pub(super) fn name(seconds: u64) -> String {
    format!("time:{seconds}")
}

/// Returns the seconds of the period that a call of `time` states.
fn seconds(call: &CallExpression) -> Option<u64> {
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    let Expression::ObjectExpression(period) = argument.as_expression()?.get_inner_expression()
    else {
        return None;
    };
    let [ObjectPropertyKind::ObjectProperty(length)] = period.properties.as_slice() else {
        return None;
    };
    let unit = match length.key.static_name()?.as_ref() {
        "minutes" => 60,
        "hours" => 3600,
        _ => return None,
    };
    let Expression::NumericLiteral(count) = length.value.get_inner_expression() else {
        return None;
    };
    let whole = count.value.fract() == 0.0 && (1.0..=DAY as f64).contains(&count.value);
    let seconds = whole.then_some(count.value as u64 * unit)?;
    DAY.is_multiple_of(seconds).then_some(seconds)
}

impl<'a> Lower<'a, '_> {
    fn period(&self, file: &str, call: &CallExpression) -> Result<u64> {
        seconds(call).ok_or_else(|| {
            self.graph.error(
                file,
                call.span,
                "LANG-47",
                "State the period as { minutes: n } or { hours: n }. Write the number in the call. It divides a day evenly, and one minute is the shortest period",
            )
        })
    }

    /// Returns the period of each call of `time`. A pattern takes the start of
    /// every period as a parameter. Compaction removes the ones that it does not
    /// use.
    pub(super) fn periods(&self) -> Result<Set<u64>> {
        self.graph
            .facts
            .calls
            .iter()
            .filter(|(_, (_, target, _))| target.is_time())
            .map(|((file, ..), (call, ..))| self.period(file, call))
            .collect()
    }

    /// Lowers a call of `time` to the start of the current period in seconds.
    pub(super) fn period_start(
        &mut self,
        f: &mut Frame,
        call: &'a CallExpression<'a>,
    ) -> Result<Value> {
        let seconds = self.period(&f.file, call)?;
        let mut value = f
            .context
            .get(&name(seconds))
            .cloned()
            .ok_or_else(|| f.fail("unbound pattern context"))?;
        value
            .trace
            .insert(self.influence(f, "time", call.span, None, false));
        Ok(f.push(
            self.ty(TypeDef::Number),
            Operation::ContextNumber { value: value.id },
            value.trace,
        ))
    }
}
