//! Display destinations shared by row projection and template rendering.

use super::*;

fn bound_text(
    editor: commonfabric_core_verify::TextEditor,
    plan: &ExecutablePlan,
    world: &crate::World,
    datum: &Datum,
) -> bool {
    let Some((key, field)) = world.inputs.get(&editor.input) else {
        return false;
    };
    let Some(relation) = plan.relations.get(&key.relation) else {
        return false;
    };
    if editor.field != *field
        || editor.row_type != relation.row_type
        || relation.scope != Scope::PerSession
    {
        return false;
    }
    let mut value = datum;
    while let Value::Some(child) = &*value.value {
        value = child;
    }
    matches!(*value.value, Value::Text(_))
        && world.field_labels.get(&(key.relation, *field)) == Some(&value.label)
        && world
            .rows
            .get(key)
            .and_then(|row| row.fields.get(field))
            .is_some_and(|stored| stored == value || stored == datum)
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
        plan: &crate::VerifiedPlan<'_>,
        world: &crate::World,
    ) -> &'a SinkClass {
        if let Some(editor) = plan.text_editor(hole)
            && bound_text(editor, plan, world, datum)
        {
            &SinkClass::Text
        } else {
            &hole.sink
        }
    }
}

pub(crate) fn hole_targets(node: &TemplateNode) -> BTreeMap<HoleId, Target> {
    let mut targets = BTreeMap::new();
    target_holes(node, &mut targets);
    targets
}

fn target_holes(node: &TemplateNode, targets: &mut BTreeMap<HoleId, Target>) {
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
