//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference,
    runtime::{Destination, Run},
};

/// Every session value that the committed run of one event wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionResult {
    pub event: Vec<u8>,
    /// The plan that declares the fields.
    pub plan: PlanHash,
    pub values: Vec<(FieldUse, views::Field)>,
}

/// Whether the browser runs the handler on values that it holds.
fn predicts(plan: &ExecutablePlan, id: HandlerId) -> bool {
    fn bound(node: &TemplateNode, id: HandlerId) -> bool {
        let (events, children) = match node {
            TemplateNode::Element {
                events, children, ..
            }
            | TemplateNode::Component {
                events, children, ..
            } => (Some(events), children.as_slice()),
            TemplateNode::Guest { events, .. } => (Some(events), &[][..]),
            TemplateNode::Fragment { children } => (None, children.as_slice()),
            _ => return false,
        };
        events.is_some_and(|events| {
            events.values().any(|event| {
                matches!(event.target, EventBindingTarget::Handler { handler } if handler == id)
                    && matches!(event.prediction, Prediction::Predict { .. })
            })
        }) || children.iter().any(|child| bound(child, id))
    }
    let effects = &plan.handlers[&id].effects;
    // Only a handler that writes through its parameters is predicted.
    !effects.writes_through_parameters.is_empty()
        && plan.templates.values().any(|t| bound(&t.root, id))
}

/// Collects what `run` wrote to the session fields of `instance`. Returns
/// nothing if the browser predicts the handler, if the handler cannot write a
/// session field, or if a value cannot leave the server and come back.
pub fn session_values(
    plan: &ExecutablePlan,
    handler: HandlerId,
    world: &World,
    run: &Run,
    instance: [u8; 32],
    partition: u32,
    labels: &LabelDictionary,
) -> Option<Vec<(FieldUse, views::Field)>> {
    let def = plan.handlers.get(&handler)?;
    if !writes_session(plan, def, world) || predicts(plan, handler) {
        return None;
    }
    let mut values = PlanTable::new();
    for entry in &run.changes {
        let RowChange::Set(key, field, value) = &entry.change else {
            continue;
        };
        let relation = &plan.relations[&key.relation];
        if relation.scope != Scope::PerSession
            || relation.presence()
            || *key != session_key(instance, key.relation, partition)
        {
            continue;
        }
        let ty = &relation.fields[field].ty;
        let inner = match &*value.value {
            Value::Some(inner) => inner,
            _ => value,
        };
        // The packed form of a pattern reference has no bound inputs.
        if matches!(*inner.value, Value::Reference(Reference::Pattern { .. })) {
            return None;
        }
        let mut packed = views::Field::pack(plan, ty, value, labels).ok()?;
        // The browser's own run creates the rows of a tab list, with other
        // identities than this run.
        let mut rows = packed.references.values();
        if rows.any(|id| plan.relations[id].scope == Scope::PerSession) {
            return None;
        }
        // The browser holds the value from now on, and cannot vouch for it. A
        // later event carries it without its label, so a value is returned only
        // if every read of the field adds the same confidentiality again.
        let declared = world.field_labels.get(&(key.relation, *field))?;
        let declared = labels.resolve(declared).ok()?;
        for label in &mut packed.labels {
            label.integrity.clear();
            let mut clauses = label.confidentiality.iter();
            if !clauses.all(|clause| declared.confidentiality().contains(clause)) {
                return None;
            }
        }
        let slot = FieldUse {
            relation: key.relation,
            field: *field,
        };
        values.insert(slot, packed);
    }
    Some(values.into_iter().collect())
}

impl SessionResult {
    /// Restores the writes under the keys that this browser uses for them.
    pub(super) fn restore(
        &self,
        plan: &ExecutablePlan,
        owner: [u8; 32],
        partition: u32,
        labels: &mut LabelDictionary,
    ) -> Result<Vec<Staged>, Refusal> {
        let mut edits = Vec::with_capacity(self.values.len());
        for (slot, value) in &self.values {
            let field = plan
                .relations
                .get(&slot.relation)
                .filter(|def| def.scope == Scope::PerSession && !def.presence())
                .and_then(|def| def.fields.get(&slot.field))
                .ok_or(Refusal::InvalidInput)?;
            let value = value.restore(plan, &field.ty, labels)?;
            let key = session_key(owner, slot.relation, partition);
            edits.push(Staged {
                bound_verbs: Default::default(),
                text: None,
                label: labels.public(),
                destination: Destination::Field(slot.relation, slot.field),
                site: InstructionSite {
                    function: FunctionId(0),
                    block_path: vec![],
                    instruction: 0,
                },
                change: RowChange::Set(key, slot.field, value),
            });
        }
        Ok(edits)
    }

    /// Whether `edit` writes a field that the server's run decides.
    pub(super) fn replaces(
        plan: &ExecutablePlan,
        edit: &Staged,
        owner: [u8; 32],
        partition: u32,
    ) -> bool {
        matches!(&edit.change, RowChange::Set(key, ..) if {
            let relation = &plan.relations[&key.relation];
            relation.scope == Scope::PerSession
                && !relation.presence()
                && *key == session_key(owner, key.relation, partition)
        })
    }
}
