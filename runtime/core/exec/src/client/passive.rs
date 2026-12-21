//! The offline reader can reconstruct plain text from a single approved
//! template. It never copies a rendered value, prediction or event.
use super::*;

pub enum TextPart {
    Literal(String),
    Column(u32),
}

/// Derived from one verified, currently mounted root.
pub struct PassiveView {
    space: [u8; 32],
    instance: [u8; 32],
    plan: PlanHash,
    view: ViewId,
    parts: Vec<TextPart>,
}

impl PassiveView {
    pub fn matches(&self, space: &[u8; 32], instance: &[u8; 32]) -> bool {
        self.space == *space && self.instance == *instance
    }

    pub fn plan(&self) -> [u8; 32] {
        self.plan.0
    }

    pub fn view(&self) -> u32 {
        self.view.0
    }

    pub fn parts(&self) -> &[TextPart] {
        &self.parts
    }
}

fn collect(node: &TemplateNode, template: &TemplateDef, parts: &mut Vec<TextPart>) -> Option<()> {
    if parts.len() >= 1024 {
        return None;
    }
    match node {
        TemplateNode::Text { value } => {
            parts.push(TextPart::Literal(
                String::from_utf16(&value.to_utf16()).ok()?,
            ));
        }
        TemplateNode::Hole { hole } => {
            let target = template.holes.get(hole)?;
            if target.sink != SinkClass::Text {
                return None;
            }
            parts.push(TextPart::Column(target.field.0));
        }
        TemplateNode::Fragment { children } => {
            for child in children {
                collect(child, template, parts)?;
            }
        }
        TemplateNode::Element {
            tag,
            attributes,
            events,
            children,
        } if attributes.is_empty() && events.is_empty() => {
            let block = match tag.index_key() {
                b"article" | b"section" | b"div" | b"p" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5"
                | b"h6" | b"br" | b"li" | b"ul" | b"ol" => true,
                b"span" | b"strong" | b"em" | b"b" | b"i" => false,
                _ => return None,
            };
            for child in children {
                collect(child, template, parts)?;
            }
            if block {
                parts.push(TextPart::Literal("\n".into()));
            }
        }
        _ => return None,
    }
    Some(())
}

impl BrowserCore {
    pub fn passive_view(&self, id: u32) -> Option<PassiveView> {
        let snapshot = self.snapshots.get(&id)?;
        let request = &snapshot.request;
        let installed = self.plans.get(&request.plan)?.verified();
        let plan = installed.executable();
        let direct = |input: &ViewInput| match input {
            ViewInput::Relation { .. } => true,
            // A server-owned release need not send singleton bindings in
            // the prediction policy. The verified input still declares
            // its storage class, and the rows subscription checks its label.
            ViewInput::Binding { input } => plan.inputs.get(input).is_some_and(|def| {
                def.scope == Some(Scope::PerSpace)
                    && matches!(def.kind, InputKind::Value)
                    && def.wish.is_none()
            }),
            _ => false,
        };
        if snapshot.needs_paint
            || snapshot.awaiting_resume
            || !request.params.is_empty()
            || !plan.views.get(&request.view)?.inputs.iter().all(direct)
            || !snapshot.support.is_empty()
            || snapshot
                .policy
                .mounts
                .as_ref()
                .is_some_and(|m| !m.is_empty())
            || plan.relations.values().any(|r| r.scope != Scope::PerSpace)
        {
            return None;
        }
        let nodes = self.subscriptions.nodes(id);
        let mut roots = nodes.values();
        let root = roots.next()?;
        if roots.next().is_some() || root.plan != request.plan {
            return None;
        }
        let template = plan.templates.get(&root.template)?;
        if template.view != request.view
            || template.holes.values().any(|hole| {
                hole.sink != SinkClass::Text
                    || plan.types.get(hole.ty.0 as usize) != Some(&TypeDef::String)
            })
        {
            return None;
        }
        let mut parts = Vec::new();
        collect(&template.root, template, &mut parts)?;
        Some(PassiveView {
            space: request.space.as_slice().try_into().ok()?,
            instance: request.instance.as_slice().try_into().ok()?,
            plan: request.plan,
            view: request.view,
            parts,
        })
    }
}
