//! The lookups that a page leaves to its parts.
//!
//! A part can declare a wish that the page does not bind (DATA-91). Only the
//! server can resolve it, so the server has to know of it before it chooses how
//! to deliver the page, and has to prepare the part itself.

use super::*;
use commonfabric_core_exec::{client::projected, instances::contains_instance_handle};
use commonfabric_core_ir::plan::{SubPlanTarget, SubPlanUseId, TemplateNode, WishSpec};

/// One wish that nothing binds, apart from the plan that declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lookup {
    pub wish: WishSpec,
    /// Whether the wish can return an instance.
    pub instance: bool,
}

/// The wishes of `part` that `bound` does not supply.
pub(crate) fn open<'a>(
    part: &'a ExecutablePlan,
    bound: impl Fn(&InputId) -> bool + 'a,
) -> impl Iterator<Item = (InputId, &'a WishSpec)> + 'a {
    part.inputs
        .iter()
        .filter(move |(id, _)| !bound(id))
        .filter_map(|(&id, input)| Some((id, input.wish.as_ref()?)))
}

/// Fields the browser would supply. A server mount can bind tab fields
/// but cannot supply a missing per-user input without a default.
pub(crate) fn kept_fields<'a>(
    part: &'a ExecutablePlan,
    bound: impl Fn(&InputId) -> bool + 'a,
) -> impl Iterator<Item = Scope> + 'a {
    part.inputs.iter().filter_map(move |(id, input)| {
        if bound(id) || input.wish.is_some() {
            return None;
        }
        match input.scope {
            Some(Scope::PerSession) => Some(Scope::PerSession),
            Some(Scope::PerUser) if input.default.is_none() => Some(Scope::PerUser),
            _ => None,
        }
    })
}

pub(crate) fn keeps_field(part: &ExecutablePlan, bound: impl Fn(&InputId) -> bool) -> bool {
    kept_fields(part, bound).next().is_some()
}

/// What the parts of a page need from the host that composes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Parts {
    /// What the parts look up for themselves.
    pub lookups: Vec<Lookup>,
    /// What the instances look up that handlers of the page or its parts make.
    /// The page can show them, but it does not compose them.
    pub made: Vec<Lookup>,
    /// Whether a part keeps a field of its own.
    pub keep_field: bool,
}

impl Parts {
    /// Every lookup that a page answers with its own authority: those of its
    /// parts, and those of the instances that handlers make.
    pub fn every(&self) -> Vec<Lookup> {
        self.lookups.iter().chain(&self.made).cloned().collect()
    }

    /// The lookups for which the server composes the page. There are none if a
    /// part keeps a field, because the server does not have its value.
    pub fn composed(&self) -> &[Lookup] {
        if self.keep_field { &[] } else { &self.lookups }
    }
}

/// The uses of patterns with which a handler of `plan` makes an instance. A page
/// shows such an instance through a reference and not as a part.
pub(crate) fn made(plan: &ExecutablePlan) -> BTreeSet<SubPlanUseId> {
    let mut made = BTreeSet::new();
    for function in &plan.functions {
        made.extend(&function.effects.creates_instances);
    }
    if !made.is_empty() {
        for template in plan.templates.values() {
            for node in projected::sites(&template.root) {
                if let TemplateNode::Application { sub_plan, .. } = node {
                    made.remove(sub_plan);
                }
            }
        }
    }
    made
}

/// Describes the parts of `plan`, at any depth. `part` returns the plan of an
/// import and its own parts. A pattern that the program chooses at run time
/// counts as a part.
pub(crate) fn in_parts<'a>(
    plan: &ExecutablePlan,
    part: impl Fn(PlanHash) -> Option<(&'a ExecutablePlan, &'a Parts)>,
) -> Parts {
    let mut found = Parts::default();
    let mut add = |hash, bound: &dyn Fn(&InputId) -> bool, drawn: bool| {
        let Some((child, nested)) = part(hash) else {
            return;
        };
        found.keep_field |= drawn && (nested.keep_field || keeps_field(child, bound));
        let own = open(child, bound).map(|(id, wish)| Lookup {
            wish: wish.clone(),
            instance: contains_instance_handle(child, child.inputs[&id].ty),
        });
        let own = own.chain(nested.lookups.iter().cloned());
        let made = nested.made.iter().cloned().map(|lookup| (lookup, false));
        for (lookup, drawn) in own.map(|lookup| (lookup, drawn)).chain(made) {
            let list = match drawn {
                true => &mut found.lookups,
                false => &mut found.made,
            };
            if !list.contains(&lookup) {
                list.push(lookup);
            }
        }
    };
    let mut applied = BTreeSet::new();
    for template in plan.templates.values() {
        for site in projected::sites(&template.root) {
            let TemplateNode::Application { sub_plan, bindings } = site else {
                continue;
            };
            let Some(site) = plan.sub_plans.get(sub_plan) else {
                continue;
            };
            if let SubPlanTarget::Plan { hash } = site.target {
                applied.insert(*sub_plan);
                let bound =
                    |id: &InputId| site.bindings.contains_key(id) || bindings.contains_key(id);
                add(hash, &bound, true);
            }
        }
    }
    let made = made(plan);
    for (id, site) in &plan.sub_plans {
        if let SubPlanTarget::Plan { hash } = site.target
            && !applied.contains(id)
        {
            let bound = |id: &InputId| site.bindings.contains_key(id);
            add(hash, &bound, !made.contains(id));
        }
    }
    found
}
