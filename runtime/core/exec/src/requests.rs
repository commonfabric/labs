//! Requests that a derived value computes. The host names the stored response
//! and collects each request that has none. Evaluating a request twice is
//! harmless, because its key identifies both the response and the request.
use crate::{
    Datum, RowKey, Value, World,
    client::valid_input,
    outbox::{DerivedRequestKey, native::Request},
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    LabelClassId,
    labels::{LabelStore, Shapes},
};
use std::{borrow::Cow, cell::RefCell, collections::HashMap};

/// The label class and time are part of the key, so only the host can form it.
pub trait Host {
    /// Returns the key of the response to `request`. An error is the text that
    /// the pattern reads.
    fn key(
        &self,
        rule: RuleId,
        request: &Request,
        labels: &mut LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str>;

    /// Identifies a second place to look for a stored answer. An absent
    /// request always uses the key of the current service.
    fn previous_sink(&self, _rule: RuleId) -> Option<[u8; 32]> {
        None
    }

    /// Reports a request that has no stored response in `world`. An error is
    /// the text that the pattern reads instead of a pending state.
    fn absent(
        &self,
        asked: Asked,
        world: &World,
        labels: &LabelDictionary,
    ) -> Result<(), Cow<'static, str>>;

    /// Reports a stored response that is `pending` or failed.
    fn unsettled(&self, asked: Asked, pending: bool);
}

/// Answers with an error where no part of the host sends a request.
pub struct Unsent;

impl Host for Unsent {
    fn key(
        &self,
        _: RuleId,
        _: &Request,
        _: &mut LabelDictionary,
    ) -> Result<DerivedRequestKey, &'static str> {
        Err("Unsupported")
    }

    fn absent(&self, _: Asked, _: &World, _: &LabelDictionary) -> Result<(), Cow<'static, str>> {
        Err("Unsupported".into())
    }

    fn unsettled(&self, _: Asked, _: bool) {}
}

/// Names the label class of each request in one evaluation. A label that has no
/// committed class gets a number of its own, under which no response is stored.
/// A shared number would count such requests against one rate.
pub struct Classes {
    committed: Shapes,
    next: Option<LabelClassId>,
    new: RefCell<HashMap<FactoredLabel, LabelClassId>>,
}

impl Classes {
    pub fn new(classes: &LabelStore) -> Self {
        Self {
            committed: classes.shapes(),
            next: classes.next_class(0).ok(),
            new: Default::default(),
        }
    }

    /// Returns `None` where the space has no class number left.
    pub fn name(&self, label: &FactoredLabel) -> Option<LabelClassId> {
        if let Some(&class) = self.committed.get(label) {
            return Some(class);
        }
        let mut new = self.new.borrow_mut();
        if let Some(&class) = new.get(label) {
            return Some(class);
        }
        let class = self.next?.checked_add(new.len().try_into().ok()?)?;
        new.insert(label.clone(), class);
        Some(class)
    }
}

/// A search key computed by a pure function of one stored row. The same
/// function runs at a commit and in the page (SEARCH-31).
pub struct RowEmbedding {
    pub rule: RuleId,
    function: FunctionId,
    relation: RelationId,
}

/// The owner operand identifies the row of a maintained search key. A
/// request for a search term has no owner and runs only on demand.
pub fn row_embeddings(plan: &ExecutablePlan) -> impl Iterator<Item = RowEmbedding> + '_ {
    let enabled = plan
        .rules
        .keys()
        .any(|&id| plan.embedding_sink(id).is_some());
    plan.functions
        .iter()
        .enumerate()
        .take(if enabled { plan.functions.len() } else { 0 })
        .filter_map(move |(i, function)| {
            let [param] = function.body.parameters.as_slice() else {
                return None;
            };
            let TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            } = plan.types[param.0 as usize]
            else {
                return None;
            };
            let rule = function
                .body
                .instructions
                .iter()
                .find_map(|ins| match ins.operation {
                    Operation::Request {
                        rule,
                        owner: Some(ValueId(0)),
                        ..
                    } if plan.embedding_sink(rule).is_some() => Some(rule),
                    _ => None,
                })?;
            // The compiler gives each stored list its own row type. Never
            // guess an owner for an ambiguous reference in a supplied plan.
            let mut sources = plan.relations.iter().filter(|(_, r)| {
                r.row_type == row_type && matches!(r.scope, Scope::PerSpace | Scope::PerUser)
            });
            let (&relation, _) = sources.next()?;
            if sources.next().is_some() {
                return None;
            }
            Some(RowEmbedding {
                rule,
                function: FunctionId(i as u32),
                relation,
            })
        })
}

impl RowEmbedding {
    /// Only absence records demand. An existing answer or a pending request
    /// for the same text and label has no further cost at the service.
    pub fn collect(&self, eval: &crate::eval::Evaluator<'_>, labels: &mut LabelDictionary) {
        // Each projection evaluates one key in the writer's partition. The
        // shared firing budget applies later to the batch of missing answers.
        // A refused key or an expensive cached prefix cannot starve later rows.
        let fuel = eval.plan().rules[&self.rule].budget.fuel;
        for (key, row) in &eval.world.rows {
            if key.relation != self.relation {
                continue;
            }
            let argument = Datum::new(
                Value::Reference(crate::Reference::Row(key.clone())),
                row.existence.clone(),
            );
            let _ = eval.function(self.function, vec![argument], labels, fuel);
        }
    }
}

/// One evaluated request. The rule's query computes its payload again from
/// `rows` when the host sends it.
#[derive(Clone, Debug)]
pub struct Asked {
    pub rule: RuleId,
    pub key: DerivedRequestKey,
    pub response: Id,
    /// The fuel the rule needs to store this request.
    pub fuel: u64,
    /// The caller arguments of the rule's query.
    pub rows: Vec<RowKey>,
    /// Text evaluated by an embedding site, including a row of a computed list.
    pub embedding: Option<Text>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{Atom, Label};

    #[test]
    fn each_new_label_has_a_class_of_its_own() {
        let store = LabelStore::default();
        let classes = Classes::new(&store);
        let mut labels = LabelDictionary::new();
        let [ada, ben] = ["ada", "ben"].map(|name| {
            let label = Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                ..Default::default()
            };
            let id = labels.intern(label).unwrap();
            labels.resolve(&id).unwrap().clone()
        });
        let first = classes.name(&ada).unwrap();
        assert_ne!(classes.name(&ben), Some(first));
        assert_eq!(classes.name(&ada), Some(first));
        assert_eq!(store.next_class(0).unwrap(), first);
    }
}
