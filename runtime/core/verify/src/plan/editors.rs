//! Verifies the text slots declared by template properties and event bindings.

use super::*;

/// The writable slot shared by every destination of one text hole.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextEditor {
    pub input: InputId,
    pub row_type: TypeId,
    pub field: FieldId,
    handler: Option<HandlerId>,
}

#[derive(Default)]
pub(super) struct Editors(Vec<(usize, Option<TextEditor>)>);

impl Editors {
    // The renderer receives the original hole by reference. Both plan table
    // implementations store entries on the heap and stay immutable after
    // verification. Slot identity distinguishes equal holes in different templates.
    pub fn record(&mut self, hole: &Hole, binding: Option<TextEditor>) {
        self.0.push((std::ptr::from_ref(hole).addr(), binding));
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

    pub fn get(&self, hole: &Hole) -> Option<TextEditor> {
        let key = std::ptr::from_ref(hole).addr();
        let index = self.0.binary_search_by_key(&key, |entry| entry.0).ok()?;
        self.0[index].1
    }
}

impl Schema<'_> {
    /// Resolves a registered text property after checking the event declarations.
    pub(super) fn editor(&self, node: &TemplateNode) -> Option<TextEditor> {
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
        let (input, handler, written) = match event.target {
            EventBindingTarget::FieldRef {
                reference: Binding::Input { input },
            } => (input, None, None),
            EventBindingTarget::Handler { handler } => {
                let definition = self.handler(handler).ok()?;
                let effects = &self.function(definition.function).ok()?.effects;
                let writes = &effects.writes_through_parameters;
                let (parameter, fields) = writes.iter().next()?;
                // A private editor may send its payload only to its bound field.
                if writes.len() != 1
                    || fields.len() != 1
                    || definition.effects.writes_through_parameters != *writes
                    || !definition.effects.writes.is_empty()
                    || !definition.effects.creates.is_empty()
                    || !definition.effects.removes.is_empty()
                    || !definition.effects.creates_instances.is_empty()
                    || !definition.effects.sends.is_empty()
                    || !definition.effects.effects.is_empty()
                {
                    return None;
                }
                (
                    *definition.state.get(parameter)?,
                    Some(handler),
                    fields.iter().next().copied(),
                )
            }
            _ => return None,
        };
        let definition = self.input(input).ok()?;
        let RefKind::Writable { row_type, field } = *self.reference(definition.ty).ok()? else {
            return None;
        };
        if written.is_some_and(|target| target != field)
            || !matches!(&definition.kind, InputKind::Reference { writes, .. } if writes.contains(&field))
            || self.ty(self.row_field(row_type, field).ok()?.ty).ok()? != &TypeDef::String
        {
            return None;
        }
        Some(TextEditor {
            input,
            row_type,
            field,
            handler,
        })
    }
}
