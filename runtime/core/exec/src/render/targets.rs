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
    /// The hole is drawn inside a `cf-shelf`, whose audience is the viewer.
    pub shelf: bool,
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
        let allowed = cfc::sink_at(
            sink,
            self.native,
            self.local,
            &value,
            evaluator.world,
            display,
            labels,
        )?;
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
        if allowed && self.shelf {
            // The verifier leaves a shelf no kind of hole but text to fill.
            let (shown, fits) = cfc::shelved(&value, *sink == SinkClass::Text, display, labels)?;
            if !fits {
                cfc::Cause::SinkCheck {
                    sink: sink.into(),
                    view: def.view,
                    template,
                    hole: id,
                }
                .refused();
            }
            return Ok(shown);
        }
        Ok(allowed.then_some(value))
    }

    /// The same hole drawn inside a shelf.
    pub fn within_shelf(mut self) -> Self {
        self.shelf = true;
        self
    }
}

pub(crate) use crate::cfc::{is_shelf, not_private};

/// The holes that select a region drawn inside a shelf of this template.
pub(crate) fn shelf_selectors(node: &TemplateNode) -> PlanKeys<HoleId> {
    let mut held = crate::cfc::shelf_holes(node);
    let drawn = hole_targets(node);
    held.retain(|hole| !drawn.contains_key(hole));
    held
}

pub(crate) fn hole_targets(node: &TemplateNode) -> PlanTable<HoleId, Target> {
    let mut targets = PlanTable::new();
    target_holes(node, false, &mut targets);
    targets
}

fn target_holes(node: &TemplateNode, shelf: bool, targets: &mut PlanTable<HoleId, Target>) {
    // One place inside a shelf holds the hole to the shelf's audience at
    // every place it is drawn, since a hole has one value in a response.
    let shelf = shelf || is_shelf(node);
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
            targets.entry(*hole).or_default().shelf |= shelf;
            return;
        }
        _ => return,
    };
    if let Some((tag, attributes)) = attributes {
        let native = node.uses_native_properties();
        for (name, attribute) in attributes {
            if let Some(hole) = attribute.hole() {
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
                    matches!(
                        (tag, name),
                        // CLIENT-93: the renderer retains these arguments in
                        // the shell's proposal. Only confirmation sends their
                        // values. Routing fields still require a public sink.
                        (b"cf-space-act", b"bindings" | b"subjects" | b"subject")
                            // CLIENT-132: the shell writes this value after
                            // the `#` of the viewer's own address bar.
                            | (b"cf-url-param", b"value")
                            | (b"cf-markdown", b"content")
                            | (b"cf-textarea", b"rows")
                            | (b"cf-button" | b"cf-textarea" | b"cf-input", b"disabled")
                    )
                };
                if let Some(target) = targets.get_mut(&hole) {
                    target.native |= native;
                    target.local &= local;
                    target.shelf |= shelf;
                } else {
                    targets.insert(
                        hole,
                        Target {
                            native,
                            local,
                            style,
                            shelf,
                        },
                    );
                }
            }
        }
    }
    for child in children {
        target_holes(child, shelf, targets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shelf_holds_every_hole_and_selector_drawn_inside_it() {
        let text = |hole| TemplateNode::Element {
            tag: "p".into(),
            attributes: Default::default(),
            events: Default::default(),
            children: vec![TemplateNode::Hole { hole: HoleId(hole) }],
        };
        let region = |selector| TemplateNode::Region {
            selector: HoleId(selector),
            arms: Default::default(),
            default: None,
        };
        let component = |name: &str, children| TemplateNode::Component {
            component: name.into(),
            properties: Default::default(),
            events: Default::default(),
            children,
        };
        let page = TemplateNode::Fragment {
            children: vec![
                text(0),
                region(1),
                component("cf-shelf", vec![text(2), text(3), region(4)]),
                // The same hole drawn again outside stays held.
                text(3),
                component("cf-card", vec![text(5), region(6)]),
            ],
        };
        let targets = hole_targets(&page);
        let held: Vec<_> = targets
            .iter()
            .filter(|(_, target)| target.shelf)
            .map(|(hole, _)| hole.0)
            .collect();
        assert_eq!(held, [2, 3]);
        assert_eq!(targets.len(), 4);
        let selectors: Vec<_> = shelf_selectors(&page).iter().map(|hole| hole.0).collect();
        assert_eq!(selectors, [4]);
        // The order of the two places does not decide it.
        let TemplateNode::Fragment { mut children } = page else {
            unreachable!()
        };
        children.reverse();
        assert!(hole_targets(&TemplateNode::Fragment { children })[&HoleId(3)].shelf);
    }

    #[test]
    fn only_shell_held_values_are_local_to_the_viewer() {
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
