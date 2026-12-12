//! Display destinations shared by row projection and template rendering.

use super::*;

/// Text controls registered by the browser binding registry.
const TEXT_CONTROLS: &[&[u8]] = &[b"cf-input", b"cf-textarea"];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Editor {
    Input(InputId),
    Handler(HandlerId),
}

impl Editor {
    fn binding(node: &TemplateNode, property: &Text) -> Option<Self> {
        let TemplateNode::Component {
            component, events, ..
        } = node
        else {
            return None;
        };
        if !TEXT_CONTROLS.contains(&component.index_key()) || property.index_key() != b"value" {
            return None;
        }
        let mut edits = events
            .iter()
            .filter(|(name, _)| matches!(name.index_key(), b"cf-input" | b"cf-change"));
        let (_, event) = edits.next()?;
        if edits.next().is_some()
            || !event
                .arguments
                .values()
                .any(|arg| matches!(arg, EventArgument::Payload { .. }))
        {
            return None;
        }
        match event.target {
            EventBindingTarget::FieldRef {
                reference: Binding::Input { input },
            } => Some(Self::Input(input)),
            EventBindingTarget::Handler { handler }
                if event.prediction == Prediction::SessionLocal =>
            {
                Some(Self::Handler(handler))
            }
            _ => None,
        }
    }

    fn input(self, plan: &ExecutablePlan) -> Option<InputId> {
        match self {
            Self::Input(input) => Some(input),
            Self::Handler(handler) => {
                let handler = plan.handlers.get(&handler)?;
                let effects = &plan.functions[handler.function.0 as usize].effects;
                let writes = &effects.writes_through_parameters;
                if writes.len() != 1 {
                    return None;
                }
                let (parameter, fields) = writes.iter().next()?;
                let input = *handler.state.get(parameter)?;
                let TypeDef::Reference {
                    kind: RefKind::Writable { field, .. },
                } = plan.types[plan.inputs[&input].ty.0 as usize]
                else {
                    return None;
                };
                (fields.len() == 1 && fields.contains(&field)).then_some(input)
            }
        }
    }

    fn bound_text(self, plan: &ExecutablePlan, world: &crate::World, datum: &Datum) -> bool {
        let Some(input) = self.input(plan) else {
            return false;
        };
        let Some((key, field)) = world.inputs.get(&input) else {
            return false;
        };
        let Some(relation) = plan.relations.get(&key.relation) else {
            return false;
        };
        let definition = &plan.inputs[&input];
        if !matches!(&definition.kind, InputKind::Reference { writes, .. } if writes.contains(field))
            || !matches!(plan.types[definition.ty.0 as usize], TypeDef::Reference {
                kind: RefKind::Writable { row_type, field: target }
            } if row_type == relation.row_type && target == *field)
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
}

/// The intersection of the destinations declared for a hole.
#[derive(Default, Clone, Copy)]
pub(crate) struct Target {
    pub native: bool,
    editor: Option<Editor>,
}

impl Target {
    pub fn sink<'a>(
        self,
        hole: &'a Hole,
        datum: &Datum,
        plan: &ExecutablePlan,
        world: &crate::World,
    ) -> &'a SinkClass {
        if let Some(editor) = self.editor
            && matches!(hole.sink, SinkClass::ComponentProperty { .. })
            && editor.bound_text(plan, world, datum)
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
            targets.entry(*hole).or_default().editor = None;
            return;
        }
        _ => return,
    };
    if let Some(attributes) = attributes {
        let native = node.uses_native_properties();
        for (name, attribute) in attributes {
            if let Attribute::Hole { hole } = attribute {
                let editor = Editor::binding(node, name);
                targets
                    .entry(*hole)
                    .and_modify(|target| {
                        target.native |= native;
                        if target.editor != editor {
                            target.editor = None;
                        }
                    })
                    .or_insert(Target { native, editor });
            }
        }
    }
    for child in children {
        target_holes(child, targets);
    }
}
