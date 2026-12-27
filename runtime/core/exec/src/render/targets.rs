//! Display destinations shared by row projection and template rendering.

use super::*;
use commonfabric_core_kernel::LabelDictionary;

pub(crate) fn bound_text(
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
    pub local: bool,
    pub style: bool,
    /// The value is the text in a text field, which a person can edit.
    pub entered: bool,
}

impl Target {
    pub fn display(
        self,
        template: TemplateId,
        id: HoleId,
        datum: &Datum,
        evaluator: &crate::eval::Evaluator,
        display: &commonfabric_core_kernel::Clearance,
        labels: &mut LabelDictionary,
    ) -> Result<Option<Datum>, Refusal> {
        use crate::cfc;
        let plan = evaluator.plan();
        let def = &plan.templates[&template];
        let hole = &def.holes[&id];
        let editor = plan.text_editor(template, id);
        let sink = if self.style {
            &SinkClass::Style
        } else if editor.is_some_and(|e| bound_text(e, evaluator, datum, labels)) {
            &SinkClass::Text
        } else {
            &hole.sink
        };
        // Conditional string literals can be enum cases. Validate the exact
        // text written to the DOM, leaving the typed row intact for events.
        // The compiler's `property_shape` sends no names for a component property
        // that becomes text here, because the client would look them up again.
        let mut value = datum.clone();
        if matches!(
            sink,
            SinkClass::Style | SinkClass::Url | SinkClass::BlobSource
        ) || matches!(sink, SinkClass::ComponentProperty { property } if self.local && property.index_key() == b"content")
        {
            let mut ty = hole.ty;
            while let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
                ty = value;
            }
            while let Value::Some(inner) = &*value.value {
                let label = cfc::join(labels, &value.label, &inner.label)?;
                value = inner.clone();
                value.label = label;
            }
            if let (TypeDef::Enum { cases }, Value::Enum(tag)) =
                (&plan.types[ty.0 as usize], &*value.value)
            {
                let text = cases.get(tag).ok_or(Refusal::InvalidInput)?;
                value = Datum::new(Value::Text(text.clone()), value.label);
            }
        }
        let allowed = if names_instance(def, id) {
            // The reference selects a view for this person. Nothing writes it
            // to the document, so whoever may read it may see the view.
            cfc::readable(&value, display, labels).map_err(|_| Refusal::Refused)?
        } else {
            cfc::sink_at(
                sink,
                self.native,
                self.local,
                &value,
                evaluator.world,
                display,
                labels,
            )?
        };
        if !allowed {
            cfc::Cause::SinkCheck {
                sink: if editor.is_some() {
                    cfc::SinkKind::Editor
                } else {
                    sink.into()
                },
                view: def.view,
                template,
                hole: id,
            }
            .refused();
        }
        Ok(allowed.then_some(value))
    }
}

/// The names under which the events of a text field send the text in it. The
/// field takes that text from its property `value`.
pub(crate) fn text_payloads(tag: &Text) -> Option<&'static [&'static [u8]]> {
    match tag.index_key() {
        b"input" | b"textarea" => Some(&[b"value"]),
        // `detail` wraps the same text in a record.
        b"cf-input" | b"cf-textarea" => Some(&[b"value", b"detail"]),
        b"cf-message-input" => Some(&[b"message"]),
        b"cf-submit-input" => Some(&[b"text", b"value", b"detail"]),
        _ => None,
    }
}

/// Whether a hole only names an instance to show. The value of a hole that is
/// also written to the document has to pass the check of that place.
fn names_instance(def: &TemplateDef, id: HoleId) -> bool {
    matches!(&def.holes[&id].sink, SinkClass::ComponentProperty { property } if property.index_key() == b"member")
        && crate::client::projected::member_holes(def).any(|hole| hole == id)
        && !hole_targets(&def.root).contains_key(&id)
}

pub(crate) fn hole_targets(node: &TemplateNode) -> PlanTable<HoleId, Target> {
    let mut targets = PlanTable::new();
    target_holes(node, &mut targets);
    targets
}

fn target_holes(node: &TemplateNode, targets: &mut PlanTable<HoleId, Target>) {
    let (attributes, children) = match node {
        TemplateNode::Element {
            tag,
            attributes,
            children,
            ..
        } => (Some((tag, attributes)), children),
        TemplateNode::Component {
            component,
            properties,
            children,
            ..
        } => (Some((component, properties)), children),
        TemplateNode::Fragment { children } => (None, children),
        TemplateNode::Guest { frame, .. } => {
            for hole in frame.bindings.iter().filter_map(|b| b.hole) {
                targets.insert(hole, Target::default());
            }
            return;
        }
        TemplateNode::Hole { hole } => {
            targets.entry(*hole).or_default();
            return;
        }
        _ => return,
    };
    if let Some((tag, attributes)) = attributes {
        let native = node.uses_native_properties();
        for (name, attribute) in attributes {
            if let Some(hole) = attribute.hole() {
                let entered = text_payloads(tag).is_some() && name.index_key() == b"value";
                let tag = tag.index_key();
                let ordinary = commonfabric_core_verify::safe_property(name);
                let name = name.index_key();
                let style = name.eq_ignore_ascii_case(b"style");
                let local = if name.eq_ignore_ascii_case(b"href") {
                    tag.eq_ignore_ascii_case(b"a")
                } else if native && !tag.contains(&b'-') {
                    // The verifier restricts native properties to scalar controls.
                    ordinary
                } else {
                    let text = |key| std::str::from_utf8(key).unwrap_or_default();
                    commonfabric_core_verify::viewer_property(text(tag), text(name))
                };
                if let Some(target) = targets.get_mut(&hole) {
                    target.native |= native;
                    target.local &= local;
                    target.entered |= entered;
                } else {
                    targets.insert(
                        hole,
                        Target {
                            native,
                            local,
                            style,
                            entered,
                        },
                    );
                }
            }
        }
    }
    for child in children {
        target_holes(child, targets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_that_also_writes_to_the_document_does_not_only_name_an_instance() {
        let member = HoleId(0);
        let view = TemplateNode::MemberView {
            member,
            interface: InterfaceId(0),
            view: ViewId(0),
        };
        let template = |children: Vec<TemplateNode>| TemplateDef {
            view: ViewId(1),
            root: TemplateNode::Fragment { children },
            holes: [(
                member,
                Hole {
                    field: FieldId(0),
                    ty: TypeId(0),
                    sink: SinkClass::ComponentProperty {
                        property: "member".into(),
                    },
                },
            )]
            .into(),
        };
        let written = TemplateNode::Hole { hole: member };
        assert!(names_instance(&template(vec![view.clone()]), member));
        assert!(!names_instance(
            &template(vec![view, written.clone()]),
            member
        ));
        assert!(!names_instance(&template(vec![written]), member));
    }

    #[test]
    fn values_held_by_the_shell_are_local_to_the_viewer() {
        let hole = HoleId(0);
        let component = |name: &str, property: &str| TemplateNode::Component {
            component: name.into(),
            properties: [(property.into(), Attribute::Hole { hole })].into(),
            events: Default::default(),
            children: vec![],
        };
        for property in ["bindings", "subjects", "subject"] {
            let control = component("cf-space-act", property);
            assert!(hole_targets(&control)[&hole].local);
            let other = component("cf-input", property);
            assert!(!hole_targets(&other)[&hole].local);
            let both = TemplateNode::Fragment {
                children: vec![control, other],
            };
            assert!(!hole_targets(&both)[&hole].local);
        }
        assert!(hole_targets(&component("cf-url-param", "value"))[&hole].local);
        assert!(!hole_targets(&component("cf-url-param", "name"))[&hole].local);
        // The names of a value do not change where it may go.
        let mut named = component("cf-space-act", "subjects");
        if let TemplateNode::Component { properties, .. } = &mut named {
            let shape = ValueShape {
                name: "".into(),
                kind: "value".into(),
                fields: vec![],
            };
            let shape = shape.into();
            properties.insert("subjects".into(), Attribute::Named { hole, shape });
        }
        assert!(hole_targets(&named)[&hole].local);
        for property in ["act", "verb", "root", "space", "role"] {
            assert!(!hole_targets(&component("cf-space-act", property))[&hole].local);
        }
    }
}
