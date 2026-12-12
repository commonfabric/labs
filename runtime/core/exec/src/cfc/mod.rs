//! Authenticated execution context and caller-visible delivery gates.

use std::rc::Rc;

use commonfabric_core_ir::plan::{ContextValue, ParameterSource, Text};
use commonfabric_core_kernel::{Clearance, KernelFault, LabelDictionary, TimedLabel};
use commonfabric_core_reference::plan_exec::{Run, RunFault};

use crate::{Datum, Reference, Refusal, Value, World};

/// Facts supplied by the authenticated host for one execution or delivery.
#[derive(Clone)]
pub struct Session {
    principal: Datum,
    clearance: Clearance,
    partition: Vec<u8>,
    trust_context: Vec<u8>,
    time: i64,
}

impl Session {
    /// Captures the session principal, partition, and trust context from the host.
    pub fn authenticated(
        principal: Text,
        principal_label: TimedLabel,
        clearance: Clearance,
        partition: Vec<u8>,
        trust_context: Vec<u8>,
        time: i64,
    ) -> Self {
        Self {
            principal: Datum::new(Value::Principal(principal), principal_label),
            clearance,
            partition,
            trust_context,
            time,
        }
    }

    /// The clearance already resolved by the host at the current policy position.
    pub fn clearance(&self) -> &Clearance {
        &self.clearance
    }

    /// Supplies ambient values independently of request parameters.
    pub(crate) fn context(&self, world: &mut World, labels: &LabelDictionary) {
        world
            .context
            .insert(ContextValue::Principal, self.principal.clone());
        world.context.insert(
            ContextValue::Time,
            Datum::new(Value::Time(self.time), labels.public()),
        );
    }

    pub(crate) fn parameter(
        &self,
        source: &ParameterSource,
        labels: &LabelDictionary,
    ) -> Option<Datum> {
        match source {
            ParameterSource::Viewer => Some(self.principal.clone()),
            ParameterSource::TimeBucket { seconds } => {
                let seconds = i64::try_from(*seconds).ok()?;
                let time = self
                    .time
                    .checked_div_euclid(seconds)?
                    .checked_mul(seconds)?;
                Some(Datum::new(Value::Time(time), labels.public()))
            }
            _ => None,
        }
    }

    pub(crate) fn principal_label(&self) -> TimedLabel {
        self.principal.label.clone()
    }

    pub(crate) fn sharing_scope(&self) -> (&[u8], &[u8]) {
        (&self.partition, &self.trust_context)
    }
}

/// Checks a compound value's shape and each of its contents through the kernel.
pub fn readable(
    datum: &Datum,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, KernelFault> {
    if !labels.can_access_id(clearance, &datum.label)? {
        return Ok(false);
    }
    let children: Box<dyn Iterator<Item = &Datum>> = match &*datum.value {
        Value::Record(fields) => Box::new(fields.values()),
        Value::Object(fields) => Box::new(fields.iter().map(|(_, value)| value)),
        Value::Array(entries) | Value::Set(entries) => Box::new(entries.iter()),
        Value::Map(entries) => Box::new(entries.iter().flat_map(|(key, value)| [key, value])),
        Value::Some(value) | Value::Union { payload: value, .. } => {
            Box::new(std::iter::once(value))
        }
        Value::Reference(Reference::Pattern { bindings, .. }) => Box::new(bindings.values()),
        _ => Box::new(std::iter::empty()),
    };
    for value in children {
        if !readable(value, clearance, labels)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Checks the event outcome and work label together before exposing any verdict.
pub(crate) fn event_admitted(
    run: &Run,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let result = run.result.as_ref().map_err(|_| Refusal::Refused)?;
    if !labels
        .can_access_id(clearance, &run.fuel_label)
        .map_err(|_| Refusal::Refused)?
        || !readable(result, clearance, labels).map_err(|_| Refusal::Refused)?
    {
        return Err(Refusal::Refused);
    }
    Ok(())
}

/// A fault crosses the delivery boundary only if both its label and the work label fit.
pub(crate) fn query_fault(fault: RunFault) -> Refusal {
    match fault {
        RunFault::FuelExhausted | RunFault::ResourceLimit | RunFault::CallDepth => Refusal::Limit,
        _ => Refusal::Refused,
    }
}

/// Compares trusted worlds for a conservative viewer class at the current position.
pub(crate) fn same_visibility(
    world: &World,
    a: &Session,
    b: &Session,
    labels: &mut LabelDictionary,
) -> bool {
    if a.sharing_scope() != b.sharing_scope() {
        return false;
    }
    let mut compare = |label: &TimedLabel| {
        matches!(
            (labels.can_access_id(a.clearance(), label), labels.can_access_id(b.clearance(), label)),
            (Ok(left), Ok(right)) if left == right
        )
    };
    let mut seen = std::collections::HashSet::new();
    fn walk(
        datum: &Datum,
        seen: &mut std::collections::HashSet<*const Value>,
        compare: &mut impl FnMut(&TimedLabel) -> bool,
    ) -> bool {
        if !compare(&datum.label) {
            return false;
        }
        if !seen.insert(Rc::as_ptr(&datum.value)) {
            return true;
        }
        let walk_values = |values: &[Datum], seen: &mut _, compare: &mut _| {
            values.iter().all(|value| walk(value, seen, compare))
        };
        match &*datum.value {
            Value::Record(fields) => fields.values().all(|v| walk(v, seen, compare)),
            Value::Object(fields) => fields.iter().all(|(_, v)| walk(v, seen, compare)),
            Value::Array(values) | Value::Set(values) => walk_values(values, seen, compare),
            Value::Map(entries) => entries
                .iter()
                .all(|(k, v)| walk(k, seen, compare) && walk(v, seen, compare)),
            Value::Some(v) | Value::Union { payload: v, .. } => walk(v, seen, compare),
            Value::Reference(Reference::Pattern { bindings, .. }) => {
                bindings.values().all(|v| walk(v, seen, compare))
            }
            _ => true,
        }
    }
    world
        .existence
        .values()
        .chain(world.existence_ceilings.values())
        .chain(world.field_labels.values())
        .chain(world.tombstones.values())
        .chain(world.row_order.values().map(|(_, label)| label))
        .all(&mut compare)
        && world.rows.values().all(|row| {
            compare(&row.existence)
                && row
                    .fields
                    .values()
                    .all(|v| walk(v, &mut seen, &mut compare))
        })
        && world
            .query_parameters
            .values()
            .all(|v| walk(v, &mut seen, &mut compare))
        && world
            .context
            .values()
            .all(|v| walk(v, &mut seen, &mut compare))
}
