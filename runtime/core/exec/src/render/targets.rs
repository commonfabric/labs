//! Display destinations shared by row projection and template rendering.

use super::*;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};

/// Whether the value is the stored text of a field that an edit of the control
/// writes, and the edit writes nothing outside of that field's row.
pub(crate) fn bound_text(
    editors: &commonfabric_core_verify::TextEditors,
    evaluator: &crate::eval::Evaluator,
    datum: &Datum,
    labels: &mut LabelDictionary,
) -> bool {
    let inputs = &evaluator.world.inputs;
    editors.fields.iter().any(|editor| {
        let Some((row, _)) = inputs.get(&editor.input) else {
            return false;
        };
        // A page can lack an input of the person's row that it does not show.
        // The server has them all when it packs the text (`knows_writes`).
        let scope = evaluator.plan().relations.get(&row.relation);
        let personal = scope.is_some_and(|def| def.scope == Scope::PerUser);
        let mut written = editors.written.iter().map(|input| inputs.get(input));
        written.all(|slot| slot.map_or(personal, |(key, _)| key == row))
            && field_text(*editor, evaluator, datum, labels)
    })
}

/// Whether every input that an edit of the control writes is known here.
pub(crate) fn knows_writes(
    editors: &commonfabric_core_verify::TextEditors,
    evaluator: &crate::eval::Evaluator,
) -> bool {
    let inputs = &evaluator.world.inputs;
    editors
        .written
        .iter()
        .all(|input| inputs.contains_key(input))
}

fn field_text(
    editor: commonfabric_core_verify::TextEditor,
    evaluator: &crate::eval::Evaluator,
    datum: &Datum,
    labels: &mut LabelDictionary,
) -> bool {
    let world = evaluator.world;
    let Some((key, field)) = world.inputs.get(&editor.input) else {
        // The page has no row for this input, so the server computed the value.
        // It compared the text with its field when it packed the page
        // (`views::pack_output`), for all arms of the control together.
        return evaluator.delivered.is_some() && fits_editor(editor, evaluator, datum, labels);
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
    let slot = (key.relation, *field);
    let Some(declared) = world.field_labels.get(&slot) else {
        return false;
    };
    let value = text(datum);
    if !fits_field(&value.label, declared, labels) {
        return false;
    }
    let Some(stored) = world.rows.get(key).and_then(|row| row.fields.get(field)) else {
        return false;
    };
    if relation.scope == Scope::PerUser {
        let destination = crate::runtime::Destination::Field(key.relation, *field);
        let Some(policy) = world.destinations.get(&destination) else {
            return false;
        };
        if labels.can_write_ids(declared, &policy.ceiling) != Ok(true)
            || policy
                .integrity
                .as_ref()
                .is_some_and(|floor| labels.satisfies_integrity_id(floor, declared) != Ok(true))
        {
            return false;
        }
    }
    // A stored default can be public even when its read carries the private
    // field floor. Compare the value as observed through that same floor.
    let Ok(projected) = crate::cfc::project_field(world, slot, &column.ty, Some(stored), labels)
    else {
        return false;
    };
    matches!(*value.value, Value::Text(_))
        && text(&projected).value == value.value
        && fits_field(&text(&projected).label, declared, labels)
}

/// Whether a text may go into the field that its control edits, judged by the
/// declarations of the plan. An arm of a conditional control can edit a field
/// other than the one that the text comes from.
fn fits_editor(
    editor: commonfabric_core_verify::TextEditor,
    evaluator: &crate::eval::Evaluator,
    datum: &Datum,
    labels: &mut LabelDictionary,
) -> bool {
    let relations = &evaluator.plan().relations;
    let mut owners = relations
        .iter()
        .filter(|(_, r)| r.row_type == editor.row_type);
    let (Some((&id, relation)), None) = (owners.next(), owners.next()) else {
        return false;
    };
    let declared = evaluator.world.field_labels.get(&(id, editor.field));
    matches!(relation.scope, Scope::PerSession | Scope::PerUser)
        && declared.is_some_and(|declared| fits_field(&text(datum).label, declared, labels))
}

/// The value inside the wrappers of an optional one.
fn text(datum: &Datum) -> &Datum {
    let mut value = datum;
    while let Value::Some(child) = &*value.value {
        value = child;
    }
    value
}

/// Whether a text is no more confidential than its field. The projection of the
/// stored value checks the integrity that the field requires. A wrapper can
/// carry the confidentiality of an optional text. The sink check demands that
/// the viewer can read the wrapper.
fn fits_field(text: &TimedLabel, declared: &TimedLabel, labels: &mut LabelDictionary) -> bool {
    labels.declare(declared, text).as_ref() == Ok(declared)
}

/// The label of an optional value and of its wrappers.
pub(crate) fn wrapped_label(
    datum: &Datum,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    let mut value = datum;
    let mut label = datum.label.clone();
    while let Value::Some(child) = &*value.value {
        label = crate::cfc::join(labels, &label, &child.label)?;
        value = child;
    }
    Ok(label)
}

/// The intersection of the destinations declared for a hole.
#[derive(Default, Clone, Copy)]
pub(crate) struct Target {
    pub native: bool,
    pub local: bool,
    pub style: bool,
}

impl Target {
    /// Whether the hole is the text of a control that is a component. If the
    /// component may not receive the text, the control is blank and the rest
    /// of the page stays (CLIENT-62).
    pub fn text_control(self, plan: &ExecutablePlan, hole: &Hole) -> bool {
        let mut ty = hole.ty;
        while let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
            ty = value;
        }
        !self.local
            && matches!(&hole.sink, SinkClass::ComponentProperty { property } if property.index_key() == b"value")
            && plan.types[ty.0 as usize] == TypeDef::String
    }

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
        let editors = plan.text_editors(template, id);
        let sink = if self.style {
            &SinkClass::Style
        } else if editors.is_some_and(|e| bound_text(e, evaluator, datum, labels)) {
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
                sink: if editors.is_some() {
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
                } else {
                    targets.insert(
                        hole,
                        Target {
                            native,
                            local,
                            style,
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
    use commonfabric_core_kernel::{Atom, IntegrityAtom, Label};

    #[test]
    fn a_text_fits_its_field_with_an_author_but_not_with_another_reader() {
        let mut labels = LabelDictionary::new();
        let mut label = |readers: &[&str], author: Option<&str>| {
            let user = |name: &&str| vec![Atom::User((*name).into())];
            let author = author.map(|name| IntegrityAtom::AuthoredBy {
                sender: name.into(),
                message_id: None,
            });
            let label = Label {
                confidentiality: readers.iter().map(user).collect(),
                integrity: author.into_iter().collect(),
            };
            labels.intern(label).unwrap()
        };
        let field = label(&["ada"], None);
        let authored = label(&["ada"], Some("ada"));
        let cases = [
            (field.clone(), true),
            (label(&[], Some("ada")), true),
            (authored.clone(), true),
            (label(&["ben"], None), false),
            (label(&["ada", "ben"], None), false),
        ];
        for (text, expected) in cases {
            assert_eq!(fits_field(&text, &field, &mut labels), expected, "{text:?}");
        }
        // The label of a field can have an author too.
        for text in [&field, &authored] {
            assert!(fits_field(text, &authored, &mut labels));
        }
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
