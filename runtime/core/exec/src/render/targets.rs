//! Display destinations shared by row projection and template rendering.

use super::*;
use commonfabric_core_kernel::LabelDictionary;

fn bound_text(
    editor: commonfabric_core_verify::TextEditor,
    evaluator: &crate::eval::Evaluator,
    datum: &Datum,
    labels: &mut LabelDictionary,
) -> bool {
    let world = evaluator.world;
    let Some((key, field)) = world.inputs.get(&editor.input) else {
        return false;
    };
    let Some(relation) = evaluator.plan().relations.get(&key.relation) else {
        return false;
    };
    if editor.field != *field
        || editor.row_type != relation.row_type
        || !matches!(relation.scope, Scope::PerSession | Scope::PerUser)
        || !evaluator.in_scope(key)
    {
        return false;
    }
    let Some(column) = relation.fields.get(field) else {
        return false;
    };
    let mut value = datum;
    while let Value::Some(child) = &*value.value {
        value = child;
    }
    let Some(stored) = world.rows.get(key).and_then(|row| row.fields.get(field)) else {
        return false;
    };
    if relation.scope == Scope::PerUser {
        let destination = crate::runtime::Destination::Field(key.relation, *field);
        let Some(policy) = world.destinations.get(&destination) else {
            return false;
        };
        if labels.can_write_ids(&value.label, &policy.ceiling) != Ok(true)
            || policy
                .integrity
                .as_ref()
                .is_some_and(|floor| labels.satisfies_integrity_id(floor, &value.label) != Ok(true))
        {
            return false;
        }
    }
    // A stored default can be public even when its read carries the private
    // field floor. Compare the value as observed through that same floor.
    let slot = (key.relation, *field);
    matches!(*value.value, Value::Text(_))
        && world.field_labels.get(&slot) == Some(&value.label)
        && crate::cfc::project_field(world, slot, &column.ty, Some(stored), labels)
            .is_ok_and(|projected| projected == *value || projected == *datum)
}

/// The intersection of the destinations declared for a hole.
#[derive(Default, Clone, Copy)]
pub(crate) struct Target {
    pub native: bool,
}

impl Target {
    pub fn sink<'a>(
        self,
        hole: &'a Hole,
        datum: &Datum,
        evaluator: &crate::eval::Evaluator,
        labels: &mut LabelDictionary,
    ) -> &'a SinkClass {
        if let Some(editor) = evaluator.plan().text_editor(hole)
            && bound_text(editor, evaluator, datum, labels)
        {
            &SinkClass::Text
        } else {
            &hole.sink
        }
    }
}

pub(crate) fn hole_targets(node: &TemplateNode) -> PlanTable<HoleId, Target> {
    let mut targets = PlanTable::new();
    target_holes(node, &mut targets);
    targets
}

fn target_holes(node: &TemplateNode, targets: &mut PlanTable<HoleId, Target>) {
    let (attributes, children) = match node {
        TemplateNode::Element {
            attributes,
            children,
            ..
        } => (Some(attributes), children),
        TemplateNode::Component {
            properties,
            children,
            ..
        } => (Some(properties), children),
        TemplateNode::Fragment { children } => (None, children),
        TemplateNode::Hole { hole } => {
            targets.entry(*hole).or_default();
            return;
        }
        _ => return,
    };
    if let Some(attributes) = attributes {
        let native = node.uses_native_properties();
        for attribute in attributes.values() {
            if let Attribute::Hole { hole } = attribute {
                targets.entry(*hole).or_default().native |= native;
            }
        }
    }
    for child in children {
        target_holes(child, targets);
    }
}
