//! A native page can load only the two executable files of a live,
//! read-only guest. Its inputs use the existing public property sink.

use super::*;

fn file<'a>(node: &'a TemplateNode, specifier: &str) -> Option<&'a GuestFile> {
    match node {
        TemplateNode::Fragment { children }
        | TemplateNode::Component { children, .. }
        | TemplateNode::Element { children, .. } => {
            children.iter().find_map(|child| file(child, specifier))
        }
        TemplateNode::Guest { frame, events }
            if frame.version == 1
                && events.is_empty()
                && frame.assets.is_empty()
                && frame.grants.is_empty()
                && frame.bindings.iter().all(|binding| {
                    binding.kind.index_key() == b"input"
                        && binding.shape.kind.index_key() == b"string"
                        && binding.hole.is_some()
                }) =>
        {
            [&frame.document, &frame.script]
                .into_iter()
                .find(|item| item.specifier.index_key() == specifier.as_bytes())
        }
        _ => None,
    }
}

impl BrowserCore {
    /// Only consult verified templates already mounted for this subscription.
    pub fn mounted_guest_file(&self, id: u32, plan: [u8; 32], path: &str) -> Option<&GuestFile> {
        let snapshot = self.snapshots.get(&id)?;
        if snapshot.needs_paint || snapshot.awaiting_resume || snapshot.request.plan.0 != plan {
            return None;
        }
        let verified = self.plans.get(&snapshot.request.plan)?.verified();
        let templates = &verified.executable().templates;
        self.subscriptions
            .nodes(id)
            .into_values()
            .find_map(|mount| {
                if mount.plan != snapshot.request.plan {
                    return None;
                }
                let template = templates.get(&mount.template)?;
                file(&template.root, path)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(path: &str) -> GuestFile {
        GuestFile {
            specifier: path.into(),
            path: "".into(),
            hash: [4; 32],
            size: 12,
            media_type: "text/html".into(),
        }
    }

    #[test]
    fn only_the_declared_files_of_a_read_only_guest_are_visible() {
        let mut node = TemplateNode::Guest {
            events: PlanTable::new(),
            frame: Box::new(GuestFrame {
                version: 1,
                document: asset("card.html"),
                script: asset("card.js"),
                assets: vec![],
                grants: vec![],
                bindings: vec![],
            }),
        };
        assert!(file(&node, "card.html").is_some());
        assert!(file(&node, "card.js").is_some());
        assert!(file(&node, "main.tsx").is_none());
        if let TemplateNode::Guest { frame, .. } = &mut node {
            frame.grants.push("gamepad".into());
        }
        assert!(file(&node, "card.js").is_none());
    }
}
