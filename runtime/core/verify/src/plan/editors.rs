//! Verifies the text slots declared by template properties and event bindings.

use super::*;

/// A writable text field that an edit of a control can change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextEditor {
    pub input: InputId,
    pub row_type: TypeId,
    pub field: FieldId,
}

/// What an edit of a control writes, shared by every destination of one text
/// hole.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextEditors {
    /// The text fields whose text the control may show. Every other written
    /// field declares at least the readers' limits of each of them.
    pub fields: Vec<TextEditor>,
    /// Every input that the edit writes. The control shows a text only if they
    /// all belong to the row of that text.
    pub written: Vec<InputId>,
    handler: Option<HandlerId>,
}

#[derive(Default)]
pub(super) struct Editors(Vec<((TemplateId, HoleId), Option<TextEditors>)>);

impl Editors {
    pub fn record(&mut self, key: (TemplateId, HoleId), binding: Option<TextEditors>) {
        self.0.push((key, binding));
    }

    pub fn finish(&mut self) {
        stable_sort_by(&mut self.0, |a, b| a.0.cmp(&b.0));
        self.0.dedup_by(|later, first| {
            if later.0 != first.0 {
                return false;
            }
            if later.1 != first.1 {
                first.1 = None;
            }
            true
        });
        self.0.retain(|entry| entry.1.is_some());
    }

    pub fn get(&self, key: (TemplateId, HoleId)) -> Option<&TextEditors> {
        let index = self.0.binary_search_by_key(&key, |entry| entry.0).ok()?;
        self.0[index].1.as_ref()
    }
}

impl Schema<'_> {
    /// Resolves a registered text property after checking the event declarations.
    pub(super) fn editor(&self, node: &TemplateNode) -> Option<TextEditors> {
        let TemplateNode::Component {
            component, events, ..
        } = node
        else {
            return None;
        };
        // Only these registry entries deliver text for the value payload.
        if !matches!(component.index_key(), b"cf-input" | b"cf-textarea") {
            return None;
        }
        let mut edits = events
            .iter()
            .filter(|(name, _)| matches!(name.index_key(), b"cf-input" | b"cf-change"));
        let (_, event) = edits.next()?;
        if edits.next().is_some() {
            return None;
        }
        let mut payloads = event.arguments.iter().filter_map(|(field, arg)| {
            if let EventArgument::Payload { name } = arg {
                Some((field, name))
            } else {
                None
            }
        });
        let (&slot, name) = payloads.next()?;
        if payloads.next().is_some() {
            return None;
        }
        // The browser exposes the scalar directly or wraps it in the
        // single-field record declared for a component's detail argument.
        let payload = self.row_field(event.argument_row_type, slot).ok()?;
        match (name.index_key(), self.ty(payload.ty).ok()?) {
            (b"value", TypeDef::String) => {}
            (b"detail", TypeDef::Record { fields }) if fields.len() == 1 => {
                let value = fields.values().next()?;
                if value.optional || self.ty(value.ty).ok()? != &TypeDef::String {
                    return None;
                }
            }
            _ => return None,
        }
        let (written, handler) = match event.target {
            EventBindingTarget::FieldRef {
                reference: Binding::Input { input },
            } => (vec![(input, None)], None),
            EventBindingTarget::Handler { handler }
            | EventBindingTarget::Reviewed { handler, .. } => {
                let definition = self.handler(handler).ok()?;
                let effects = &self.function(definition.function).ok()?.effects;
                let writes = &effects.writes_through_parameters;
                // The event does not say whose text it carries. So the handler
                // may change nothing except the fields checked below.
                if definition.effects.writes_through_parameters != *writes
                    || !definition.effects.writes.is_empty()
                    || !definition.effects.creates.is_empty()
                    || !definition.effects.removes.is_empty()
                    || !definition.effects.creates_instances.is_empty()
                    || !definition.effects.sends.is_empty()
                    || !definition.effects.effects.is_empty()
                {
                    return None;
                }
                let mut written = Vec::new();
                for (parameter, fields) in writes {
                    let input = *definition.state.get(parameter)?;
                    written.extend(fields.iter().map(|&field| (input, Some(field))));
                }
                (written, Some(handler))
            }
            _ => return None,
        };
        let mut slots = Vec::new();
        for &(input, target) in &written {
            let definition = self.input(input).ok()?;
            let RefKind::Writable { row_type, field } = *self.reference(definition.ty).ok()? else {
                return None;
            };
            if target.is_some_and(|target| target != field)
                || !matches!(&definition.kind, InputKind::Reference { writes, .. } if writes.contains(&field))
            {
                return None;
            }
            slots.push(TextEditor {
                input,
                row_type,
                field,
            });
        }
        let mut fields = Vec::new();
        for &slot in &slots {
            let ty = self.row_field(slot.row_type, slot.field).ok()?.ty;
            if self.ty(ty).ok()? == &TypeDef::String
                && slots.iter().all(|other| self.keeps_readers(slot, *other))
            {
                fields.push(slot);
            }
        }
        if fields.is_empty() {
            return None;
        }
        Some(TextEditors {
            fields,
            written: slots.iter().map(|slot| slot.input).collect(),
            handler,
        })
    }

    /// Whether `other` is a field of the same row that declares every limit on
    /// readers that `text` declares. A value derived from the text can then go
    /// there without its label.
    fn keeps_readers(&self, text: TextEditor, other: TextEditor) -> bool {
        let limits = |relation: &RelationDef, field: FieldId| {
            let policy = self
                .plan
                .policies
                .get(&relation.fields.get(&field)?.floor?)?;
            Some(policy.confidentiality.clauses.clone())
        };
        if text == other {
            return true;
        }
        let mut relations = self
            .plan
            .relations
            .values()
            .filter(|relation| relation.row_type == text.row_type)
            .peekable();
        text.row_type == other.row_type
            && relations.peek().is_some()
            && relations.all(|relation| {
                let kept = limits(relation, other.field).unwrap_or_default();
                let needed = limits(relation, text.field).unwrap_or_default();
                needed.iter().all(|clause| kept.contains(clause))
            })
    }
}
