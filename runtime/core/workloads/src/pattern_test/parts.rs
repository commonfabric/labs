//! Says when a control can be inside a part of a page. A test draws only the
//! view of the instance that it selects, and not the patterns that the view
//! applies.

use super::*;
use commonfabric_core_exec::eval::constant_datum;

/// The view of a part, as far as its plan alone tells what it draws.
struct Part<'a> {
    plan: &'a ExecutablePlan,
    public: TimedLabel,
}

impl Part<'_> {
    /// Returns the text of an attribute, or `None` if it is absent or computed.
    fn attribute(&self, attributes: &PlanTable<Text, Attribute>, name: &str) -> Option<String> {
        let Attribute::Constant { value } = attributes.get(&Text::from(name))? else {
            return None;
        };
        let Constant::Value { ty, value } = &self.plan.constants[value.0 as usize] else {
            return None;
        };
        let datum = constant_datum(value, &self.public);
        commonfabric_core_exec::cfc::disclosure_text(self.plan, *ty, &datum)
    }

    /// Returns the text of an element, or `None` if a part of it is computed.
    fn content(&self, children: &[TemplateNode]) -> Option<String> {
        let mut content = String::new();
        for child in children {
            match child {
                TemplateNode::Text { value } => content.push_str(&text(value)),
                TemplateNode::Fragment { children } => {
                    content.push_str(&self.content(children)?);
                }
                TemplateNode::Element {
                    attributes,
                    children,
                    ..
                }
                | TemplateNode::Component {
                    properties: attributes,
                    children,
                    ..
                } if attributes.is_empty() => content.push_str(&self.content(children)?),
                _ => return None,
            }
        }
        Some(content)
    }

    /// Whether a template of the part has a control with this fixed name.
    fn has(&self, role: &str, name: &str) -> bool {
        let templates = self.plan.templates.values();
        let mut pending: Vec<_> = templates.map(|template| &template.root).collect();
        while let Some(node) = pending.pop() {
            let (tag, attributes, children) = match node {
                TemplateNode::Fragment { children } => {
                    pending.extend(children);
                    continue;
                }
                TemplateNode::Element {
                    tag,
                    attributes,
                    children,
                    ..
                }
                | TemplateNode::Component {
                    component: tag,
                    properties: attributes,
                    children,
                    ..
                } => (text(tag), attributes, children),
                _ => continue,
            };
            let attribute = |name: &str| self.attribute(attributes, name);
            if attribute("hidden").is_some_and(|hidden| hidden != "false")
                || attribute("aria-hidden").as_deref() == Some("true")
            {
                continue;
            }
            pending.extend(children);
            if name.is_empty() && tag == role {
                return true;
            }
            let interactive =
                attribute("interactive").is_some_and(|v| !v.is_empty() && v != "false");
            let own = attribute("role")
                .unwrap_or_else(|| controls::default_role(&tag, interactive).into());
            if role.is_empty() || own != role {
                continue;
            }
            let label = attribute("aria-label").filter(|label| !label.trim().is_empty());
            let shown = label.or_else(|| {
                let content = self.content(children)?;
                match tag.as_str() {
                    "cf-chip" | "cf-list-item" if content.trim().is_empty() => attribute("label"),
                    _ => Some(content),
                }
            });
            if shown
                .is_some_and(|shown| shown.split_whitespace().collect::<Vec<_>>().join(" ") == name)
            {
                return true;
            }
        }
        false
    }
}

const UNDRAWN: &str = "`cf test` does not draw the parts of a page";

impl Runner<'_> {
    /// Returns the names of the parts, and the first one that has the control.
    fn parts(
        &self,
        index: usize,
        sites: &[SubPlanUseId],
        role: &str,
        name: &str,
    ) -> (Vec<String>, Option<String>) {
        let instance = &self.instances[index];
        let mut names = vec![];
        let mut holder = None;
        let host = instance.plan.verified();
        let mut pending = vec![];
        let targets = |plan: &ExecutablePlan, sites: &mut dyn Iterator<Item = SubPlanUseId>| {
            sites
                .filter_map(|site| match plan.sub_plans[&site].target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect::<Vec<_>>()
        };
        pending.extend(targets(&host, &mut sites.iter().copied()));
        let mut seen = std::collections::BTreeSet::new();
        while let Some(hash) = pending.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let Some((name_of_part, plan)) = instance.linked(hash) else {
                continue;
            };
            let part = Part {
                plan: &plan,
                public: self.labels.public(),
            };
            if holder.is_none() && part.has(role, name) {
                holder = Some(name_of_part.clone());
            }
            names.push(name_of_part);
            pending.extend(targets(&plan, &mut plan.sub_plans.keys().copied()));
        }
        (names, holder)
    }

    /// Fails if the view does not show the control but one of its parts has it.
    pub(super) fn absent(
        &self,
        index: usize,
        sites: &[SubPlanUseId],
        role: &str,
        name: &str,
    ) -> Result<()> {
        match self.parts(index, sites, role, name).1 {
            Some(part) => Err(format!(
                "cannot tell whether the control is there: the part `{part}` has one, and {UNDRAWN}"
            )),
            None => Ok(()),
        }
    }

    /// Adds to a message about a missing control where it can be.
    pub(super) fn parts_hint(
        &self,
        index: usize,
        sites: &[SubPlanUseId],
        role: &str,
        name: &str,
    ) -> String {
        if sites.is_empty() {
            return String::new();
        }
        match self.parts(index, sites, role, name) {
            (_, Some(part)) => format!("; the part `{part}` has one, and {UNDRAWN}"),
            (names, None) if names.is_empty() => format!("; {UNDRAWN}, which can have it"),
            (names, None) => format!("; {UNDRAWN}, which can have it: {}", names.join(", ")),
        }
    }
}
