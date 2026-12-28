//! The lookups that a page leaves to its parts.
//!
//! A part can declare a wish that the page does not bind (DATA-91). Only the
//! server can resolve it, so the server has to know of it before it chooses how
//! to deliver the page, and has to prepare the part itself.

use super::*;
use commonfabric_core_exec::{client::projected, instances::contains_instance_handle};
use commonfabric_core_ir::plan::{SubPlanTarget, TemplateNode, WishSpec};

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

/// Whether `part` has a field of its own, which `bound` does not supply, and
/// which does not read as its default on the server too. Only the browser has the
/// value of a session field, so only the browser can compose such a part.
pub(crate) fn keeps_field(part: &ExecutablePlan, bound: impl Fn(&InputId) -> bool) -> bool {
    part.inputs.iter().any(|(id, input)| {
        !bound(id)
            && input.wish.is_none()
            && match input.scope {
                Some(Scope::PerSession) => true,
                Some(Scope::PerUser) => input.default.is_none(),
                _ => false,
            }
    })
}

/// What the parts of a page need from the host that composes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Parts {
    /// What the parts look up for themselves.
    pub lookups: Vec<Lookup>,
    /// Whether a part keeps a field of its own.
    pub keep_field: bool,
}

impl Parts {
    /// The lookups for which the server composes the page. There are none if a
    /// part keeps a field, because the server does not have its value.
    pub fn composed(&self) -> &[Lookup] {
        if self.keep_field { &[] } else { &self.lookups }
    }
}

/// Describes the parts of `plan`, at any depth. `part` returns the plan of an
/// import and its own parts. A pattern that the program chooses at run time
/// counts as a part.
pub(crate) fn in_parts<'a>(
    plan: &ExecutablePlan,
    part: impl Fn(PlanHash) -> Option<(&'a ExecutablePlan, &'a Parts)>,
) -> Parts {
    let mut found = Vec::new();
    let mut keep_field = false;
    let mut add = |hash, bound: &dyn Fn(&InputId) -> bool| {
        let Some((child, nested)) = part(hash) else {
            return;
        };
        keep_field |= nested.keep_field || keeps_field(child, bound);
        let own = open(child, bound).map(|(id, wish)| Lookup {
            wish: wish.clone(),
            instance: contains_instance_handle(child, child.inputs[&id].ty),
        });
        for lookup in own.chain(nested.lookups.iter().cloned()) {
            if !found.contains(&lookup) {
                found.push(lookup);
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
                add(hash, &|id| {
                    site.bindings.contains_key(id) || bindings.contains_key(id)
                });
            }
        }
    }
    for (id, site) in &plan.sub_plans {
        if let SubPlanTarget::Plan { hash } = site.target
            && !applied.contains(id)
        {
            add(hash, &|id| site.bindings.contains_key(id));
        }
    }
    Parts {
        lookups: found,
        keep_field,
    }
}
