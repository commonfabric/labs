//! Says when a control can be inside a part of a page. A test draws only the
//! view of the instance that it selects, and not the patterns that the view
//! applies.

use super::*;
use commonfabric_core_exec::eval::constant_datum;

/// Looks for a control in the view of a part, as far as the plan alone tells
/// what the view draws. An arm of a condition and an item of a list count as
/// drawn. A name that the part computes is not known, and neither is a control
/// with that name.
struct Part<'a> {
    plan: &'a ExecutablePlan,
    public: TimedLabel,
    role: &'a str,
    name: &'a str,
    found: bool,
    /// The parts that this one applies.
    parts: Vec<SubPlanUseId>,
    /// The templates around the current node.
    open: std::collections::BTreeSet<TemplateId>,
}

/// What a node adds to the accessible name of the element around it. `None`
/// stands for a computed text.
struct Named {
    all: Option<String>,
    /// The same without the elements in a named slot.
    own: Option<String>,
}

impl Named {
    fn fixed(text: &str) -> Self {
        Self {
            all: Some(text.into()),
            own: Some(text.into()),
        }
    }

    const COMPUTED: Self = Self {
        all: None,
        own: None,
    };
}

/// Joins two texts, if both are known.
fn join(first: Option<String>, second: Option<String>) -> Option<String> {
    Some(first? + &second?)
}

impl Part<'_> {
    /// Walks the view that a page shows for the part.
    fn view(&mut self) {
        let plan = self.plan;
        let presentations = &plan.interface.presentations;
        let view = plan.interface.web_presentation().or_else(|| {
            plan.views.iter().find_map(|(&id, view)| {
                (view.template.is_some() && !presentations.contains_key(&id)).then_some(id)
            })
        });
        if let Some(template) = view.and_then(|view| plan.views.get(&view)?.template) {
            self.template(template, false);
        }
    }

    fn template(&mut self, id: TemplateId, collapsible: bool) {
        let plan = self.plan;
        if let Some(template) = plan.templates.get(&id)
            && self.open.insert(id)
        {
            self.visit(&template.root, collapsible);
            self.open.remove(&id);
        }
    }

    /// Returns the text of an attribute, or an empty text if it is absent. The
    /// result is `None` if the part computes it.
    fn attribute(&self, attributes: &PlanTable<Text, Attribute>, name: &str) -> Option<String> {
        let Some(attribute) = attributes.get(&Text::from(name)) else {
            return Some(String::new());
        };
        let Attribute::Constant { value } = attribute else {
            return None;
        };
        let Constant::Value { ty, value } = &self.plan.constants[value.0 as usize] else {
            return None;
        };
        let datum = constant_datum(value, &self.public);
        Some(
            commonfabric_core_exec::cfc::disclosure_text(self.plan, *ty, &datum)
                .unwrap_or_default(),
        )
    }

    /// Visits a node as `controls::Tree::visit` does. `collapsible` says whether
    /// the nearest element around it is a `cf-collapsible`.
    fn visit(&mut self, node: &TemplateNode, collapsible: bool) -> Named {
        let (tag, attributes, children) = match node {
            TemplateNode::Text { value } => return Named::fixed(&text(value)),
            TemplateNode::Hole { .. } => return Named::COMPUTED,
            TemplateNode::Region { arms, default, .. } => {
                for &arm in arms.values().chain(default) {
                    self.template(arm, collapsible);
                }
                return Named::COMPUTED;
            }
            TemplateNode::List { item, .. } => {
                self.template(*item, collapsible);
                return Named::COMPUTED;
            }
            TemplateNode::Fragment { children } => return self.children(children, collapsible),
            TemplateNode::Application { sub_plan, .. } => {
                self.parts.push(*sub_plan);
                return Named::fixed("");
            }
            TemplateNode::MemberView { .. } | TemplateNode::Guest { .. } => {
                return Named::fixed("");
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
        };
        let attribute = |name: &str| self.attribute(attributes, name);
        let set = |value: &str| !value.is_empty() && value != "false";
        let flag = |name: &str| attribute(name).is_some_and(|value| set(&value));
        let hidden = attribute("hidden");
        let unread = attribute("aria-hidden");
        let written = attributes.contains_key(&Text::from("hidden"));
        if written && hidden.as_deref().is_some_and(|hidden| hidden != "false")
            || unread.as_deref() == Some("true")
        {
            return Named::fixed("");
        }
        let chip = tag == "cf-chip";
        let labeled = chip || tag == "cf-list-item";
        let role = match attributes.contains_key(&Text::from("role")) {
            true => attribute("role"),
            false => Some(controls::default_role(&tag, flag("interactive")).into()),
        };
        let slot = attribute("slot");
        let trigger = collapsible
            && slot.as_deref() == Some("trigger")
            && !(tag == "cf-list-item" && flag("disabled"));
        let role = role.map(|role| match role.is_empty() && trigger {
            true => "button".to_string(),
            false => role,
        });
        let label = attribute("aria-label");
        let shown = attribute("label");
        let removable = chip && flag("removable");

        let content = self.children(children, tag == "cf-collapsible");
        let named = match content.own {
            Some(own) if labeled && own.trim().is_empty() => shown,
            own if labeled => own,
            _ => content.all.clone(),
        };
        let own_name = match &label {
            Some(label) if label.trim().is_empty() => named,
            label => label.clone(),
        };
        let own_name = own_name.map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "));
        let (asked_role, asked) = (self.role, self.name);
        self.found |= asked.is_empty() && tag == asked_role;
        if !asked_role.is_empty()
            && let Some(name) = &own_name
        {
            self.found |= role.as_deref() == Some(asked_role) && name == asked;
            self.found |=
                removable && asked_role == "button" && format!("Remove {name}").trim_end() == asked;
        }

        let all = match &label {
            Some(label) if tag == "svg" && !label.trim().is_empty() => Some(label.clone()),
            None if tag == "svg" => None,
            _ => content.all,
        };
        // A computed attribute can hide the element.
        let all = hidden.and(unread).and(all);
        let own = match slot.as_deref() {
            Some("") => all.clone(),
            Some(_) => Some(String::new()),
            None => None,
        };
        Named { all, own }
    }

    fn children(&mut self, children: &[TemplateNode], collapsible: bool) -> Named {
        let mut result = Named::fixed("");
        for child in children {
            let next = self.visit(child, collapsible);
            result = Named {
                all: join(result.all, next.all),
                own: join(result.own, next.own),
            };
        }
        result
    }
}

const UNDRAWN: &str = "`cf test` does not draw the parts of a page";

impl Runner<'_> {
    /// Returns the names of the parts that the sites can show, and the first one
    /// that has the control.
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
        // The page selects such a part from a value, so its plan is not known.
        let mut selected = false;
        let mut targets = |plan: &ExecutablePlan, sites: &[SubPlanUseId]| {
            let targets = sites
                .iter()
                .filter_map(|site| match plan.sub_plans[site].target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => {
                        selected = true;
                        None
                    }
                });
            targets.collect::<Vec<_>>()
        };
        pending.extend(targets(&host, sites));
        let mut seen = std::collections::BTreeSet::new();
        while let Some(hash) = pending.pop() {
            if !seen.insert(hash) {
                continue;
            }
            let Some((name_of_part, plan)) = instance.linked(hash) else {
                continue;
            };
            let mut part = Part {
                plan: &plan,
                public: self.labels.public(),
                role,
                name,
                found: false,
                parts: vec![],
                open: Default::default(),
            };
            part.view();
            if holder.is_none() && part.found {
                holder = Some(name_of_part.clone());
            }
            names.push(name_of_part);
            pending.extend(targets(&plan, &part.parts));
        }
        if selected {
            names.push("a part that a value selects".into());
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
            (names, None) => format!("; {UNDRAWN}, which can have it: {}", names.join(", ")),
        }
    }
}
