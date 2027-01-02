//! What the tab's own edits decide in a view that the server finished.
//!
//! A row has the columns of both arms of a condition, and those of the closed
//! arm hold defaults. An edit that opens the other arm gives it columns that
//! the browser has to fill before it shows the arm.

use super::{
    views::{Drafts, producer},
    *,
};

/// The columns of one query that depend on conditions which the tab edited.
#[derive(Default)]
pub(super) struct Arms {
    /// Each column that constants and the inputs of the tab decide.
    values: PlanMap<u32, Datum>,
    /// Selectors of regions whose open arm has a column that only the server
    /// can compute, with the new condition.
    waiting: PlanMap<u32, bool>,
}

/// The columns of a row that stay as the server sent them.
pub(super) struct Kept(Vec<(u32, Datum)>);

impl Arms {
    /// `own` has the inputs of the tab by the parameter that holds each, and
    /// `drafts` those among them that the tab edited.
    pub fn new(
        drafts: &Drafts<'_>,
        own: &PlanMap<ValueId, Datum>,
        query: QueryId,
        body: &Block,
        root: ValueId,
        labels: &mut LabelDictionary,
    ) -> Self {
        let Some((_, Operation::RecordNew { fields })) = producer(body, root) else {
            return Self::default();
        };
        let plan = drafts.plan;
        let mut values = PlanMap::new();
        let mut unknown = PlanSet::new();
        for entry in fields {
            let (body, slot) = drafts.origin(body, entry.value);
            let Some(condition) = condition(body, slot) else {
                continue;
            };
            if !matches!(drafts.copies.get(&condition), Some(c) if is_bool(c)) {
                continue;
            }
            match known(plan, body, slot, own, labels) {
                Some(value) => {
                    values.insert(entry.field, (condition, value));
                }
                None => {
                    unknown.insert(condition);
                }
            }
        }
        let mut waiting = PlanMap::new();
        if !unknown.is_empty() {
            let selectors = selectors(plan, query);
            for entry in fields {
                let (body, slot) = drafts.origin(body, entry.value);
                if producer(body, slot).is_none()
                    && unknown.contains(&slot)
                    && selectors.contains(&FieldId(entry.field))
                    && let Value::Bool(value) = *drafts.copies[&slot].value
                {
                    waiting.insert(entry.field, value);
                }
            }
        }
        let known = values.into_iter();
        let known = known.filter(|(_, (condition, _))| !unknown.contains(condition));
        Self {
            values: known.map(|(field, (_, value))| (field, value)).collect(),
            waiting,
        }
    }

    /// Returns the selectors that `row` keeps until the answer. Call it before
    /// the edits reach the row.
    pub fn keep(&self, row: &Datum) -> Kept {
        let Value::Record(fields) = &*row.value else {
            return Kept(vec![]);
        };
        let kept = self.waiting.iter().filter_map(|(id, new)| {
            let old = fields.get(id)?;
            let differs = !matches!(*old.value, Value::Bool(value) if value == *new);
            differs.then(|| (*id, old.clone()))
        });
        Kept(kept.collect())
    }

    /// Fills the columns of the arms that the edits opened.
    pub fn fill(
        &self,
        row: &mut Datum,
        kept: Kept,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        let Value::Record(fields) = Rc::make_mut(&mut row.value) else {
            return Ok(());
        };
        for (id, value) in &self.values {
            if let Some(column) = fields.get_mut(id) {
                let label = labels
                    .join_ids(&value.label, &column.label)
                    .map_err(|_| Refusal::Refused)?;
                *column = Datum::new((*value.value).clone(), label);
            }
        }
        fields.extend(kept.0);
        Ok(())
    }
}

fn is_bool(value: &Datum) -> bool {
    matches!(*value.value, Value::Bool(_))
}

/// The columns that choose the arm of a region in the rows of `query`.
fn selectors(plan: &ExecutablePlan, query: QueryId) -> PlanSet<FieldId> {
    let templates = plan.templates.values();
    let templates = templates.filter(|t| plan.views[&t.view].query == query);
    let selectors = templates.flat_map(|template| {
        views::regions_and_lists(&template.root).filter_map(|node| match node {
            TemplateNode::Region { selector, .. } => Some(template.holes[selector].field),
            _ => None,
        })
    });
    selectors.collect()
}

/// The condition whose arms yield a value, or yield the record that has it.
fn condition(body: &Block, slot: ValueId) -> Option<ValueId> {
    match producer(body, slot)?.1 {
        Operation::If { condition, .. } => Some(*condition),
        Operation::RecordGet { record, .. } => match producer(body, *record)?.1 {
            Operation::If { condition, .. } => Some(*condition),
            _ => None,
        },
        _ => None,
    }
}

/// Computes a value from constants and `own`, the known parameters of `body`.
/// The label of a condition joins that of the arm that it chooses.
fn known(
    plan: &ExecutablePlan,
    body: &Block,
    slot: ValueId,
    own: &PlanMap<ValueId, Datum>,
    labels: &mut LabelDictionary,
) -> Option<Datum> {
    let Some((_, operation)) = producer(body, slot) else {
        return own.get(&slot).cloned();
    };
    let public = labels.public();
    match operation {
        Operation::Constant { constant } => match &plan.constants[constant.0 as usize] {
            Constant::Value { value, .. } => Some(crate::eval::constant_datum(value, &public)),
            _ => None,
        },
        Operation::OptionalNone => Some(Datum::new(Value::Undefined, public)),
        Operation::OptionalSome { value } => {
            let value = known(plan, body, *value, own, labels)?;
            Some(Datum::new(Value::Some(value), public))
        }
        Operation::If { .. } => {
            let (arm, slot, own, label) = chosen(plan, body, slot, own, labels)?;
            let value = known(plan, &arm.body, slot, &own, labels)?;
            let label = labels.join_ids(&label, &value.label).ok()?;
            Some(Datum::new((*value.value).clone(), label))
        }
        Operation::RecordGet { record, field } => member(plan, body, *record, *field, own, labels),
        _ => None,
    }
}

/// Computes one field of a record. The other fields can be unknown.
fn member(
    plan: &ExecutablePlan,
    body: &Block,
    record: ValueId,
    field: u32,
    own: &PlanMap<ValueId, Datum>,
    labels: &mut LabelDictionary,
) -> Option<Datum> {
    match producer(body, record)?.1 {
        Operation::RecordNew { fields } => {
            let entry = fields.iter().find(|entry| entry.field == field)?;
            known(plan, body, entry.value, own, labels)
        }
        Operation::If { .. } => {
            let (arm, slot, own, label) = chosen(plan, body, record, own, labels)?;
            let value = member(plan, &arm.body, slot, field, &own, labels)?;
            let label = labels.join_ids(&label, &value.label).ok()?;
            Some(Datum::new((*value.value).clone(), label))
        }
        _ => None,
    }
}

/// The arm that a known condition opens, the value that it yields, its known
/// parameters, and the label of the condition.
#[allow(clippy::type_complexity)]
fn chosen<'a>(
    plan: &ExecutablePlan,
    body: &'a Block,
    slot: ValueId,
    own: &PlanMap<ValueId, Datum>,
    labels: &mut LabelDictionary,
) -> Option<(&'a Arm, ValueId, PlanMap<ValueId, Datum>, TimedLabel)> {
    let (_, Operation::If { condition, yes, no }) = producer(body, slot)? else {
        return None;
    };
    let condition = known(plan, body, *condition, own, labels)?;
    let arm = match *condition.value {
        Value::Bool(true) => yes,
        Value::Bool(false) => no,
        _ => return None,
    };
    let Exit::Yield { value: Some(slot) } = arm.body.exit else {
        return None;
    };
    let parameters = arm.arguments.iter().enumerate();
    let own = parameters
        .filter_map(|(i, id)| Some((ValueId(i as u32), known(plan, body, *id, own, labels)?)))
        .collect();
    Some((arm, slot, own, condition.label))
}
