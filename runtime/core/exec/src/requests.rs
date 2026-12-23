//! Requests that a derived value computes. The host names the stored response
//! and collects each request that has none. Evaluating a request twice is
//! harmless, because its key identifies both the response and the request.
use crate::{
    Datum, RowKey, Value, World,
    client::valid_input,
    outbox::{DerivedRequestKey, native::Request},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};

/// The label class and time are part of the key, so only the host can form it.
pub trait Host {
    /// Returns the key of the response to `request`. An error is the text that
    /// the pattern reads.
    fn key(
        &self,
        rule: RuleId,
        request: &Request,
        labels: &LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str>;

    /// Reports a request that has no stored response in `world`. An error is
    /// the text that the pattern reads instead of a pending state.
    fn absent(
        &self,
        asked: Asked,
        world: &World,
        labels: &LabelDictionary,
    ) -> Result<(), &'static str>;

    /// Reports a stored response that is pending or failed.
    fn unsettled(&self, asked: Asked);
}

/// Answers with an error where no part of the host sends a request.
pub struct Unsent;

impl Host for Unsent {
    fn key(
        &self,
        _: RuleId,
        _: &Request,
        _: &LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str> {
        Err("MissingPayer")
    }

    fn absent(&self, _: Asked, _: &World, _: &LabelDictionary) -> Result<(), &'static str> {
        Err("MissingPayer")
    }

    fn unsettled(&self, _: Asked) {}
}

/// One evaluated request. The rule's query computes its payload again from
/// `rows` when the host sends it.
#[derive(Clone, Debug)]
pub struct Asked {
    pub rule: RuleId,
    pub key: DerivedRequestKey,
    pub response: Id,
    /// The caller arguments of the rule's query.
    pub rows: Vec<RowKey>,
    /// The stored row whose projection asked.
    pub owner: Option<Id>,
    /// Covers the payload and the control flow that reached the request.
    pub label: TimedLabel,
}

/// What a pattern reads from a request.
pub enum Reply {
    Idle,
    Pending,
    Settled(Result<Value, String>),
}

impl Reply {
    /// Builds the record `{error, pending, result}` with one label, because the
    /// presence of each member discloses the response.
    pub fn record(self, plan: &ExecutablePlan, ty: TypeId, label: &TimedLabel) -> Value {
        let datum = |v| Datum::new(v, label.clone());
        let mut record = PlanTable::from([(1, datum(Value::Bool(matches!(self, Self::Pending))))]);
        let member = |id, value| {
            let TypeDef::Record { fields } = &plan.types[ty.0 as usize] else {
                return None;
            };
            let field = fields.get(&id)?;
            let mut value = datum(value);
            if matches!(plan.types[field.ty.0 as usize], TypeDef::Optional { .. })
                && !matches!(*value.value, Value::Some(_) | Value::Undefined)
            {
                value = datum(Value::Some(value));
            }
            valid_input(plan, field, &value).then_some(value)
        };
        if let Self::Settled(result) = self {
            match result.and_then(|value| member(2, value).ok_or_else(|| "Decode".to_owned())) {
                Ok(value) => {
                    record.insert(2, value);
                }
                Err(error) => {
                    if let Some(value) = member(0, Value::Text(error.as_str().into())) {
                        record.insert(0, value);
                    }
                }
            }
        }
        Value::Record(record)
    }
}
