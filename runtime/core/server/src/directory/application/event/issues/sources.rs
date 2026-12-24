//! Keeps the other spaces that each trigger query reads in the catalog, so that
//! a commit in one of them evaluates the rule while nobody has a page open.
use super::*;
use crate::directory::{catalog::RuleSources, create::Shared};
use commonfabric_core_ir::plan::RuleDef;

/// Whether a change in another space evaluates `rule`. A call in the user scope
/// waits until its person reads it.
pub(super) fn watches(rule: &RuleDef) -> bool {
    matches!(rule.trigger, RuleTrigger::Change)
        && matches!(
            rule.principal,
            RulePrincipal::Writer {
                scope: Scope::PerSpace,
                ..
            }
        )
}

/// The rules of `instance` that a change in another space evaluates.
pub(super) fn watching(
    instance: Id,
    plan: &ExecutablePlan,
) -> impl Iterator<Item = ([u8; 32], RuleId)> + '_ {
    let rules = plan.rules.iter().filter(|(_, rule)| watches(rule));
    rules.map(move |(&id, _)| (*instance.as_bytes(), id))
}

/// What the catalog has for the rules of `space`, read once.
fn recorded<'a>(
    cached: &'a mut Option<RuleSources>,
    directory: &Shared,
    space: SpaceId,
) -> HostResult<&'a mut RuleSources> {
    if cached.is_none() {
        *cached = Some(directory.catalog.rule_sources(space)?);
    }
    Ok(cached.as_mut().expect("rule sources"))
}

impl Live {
    /// Records that the trigger query of a rule read `sources`. If the
    /// evaluation was not `whole`, the query can read more than these. Returns
    /// whether the rule has to be evaluated again: a commit in a space that was
    /// not recorded before can have come after the read and woken nobody.
    pub(super) fn watch_sources(
        &mut self,
        rule: RuleKey,
        mut sources: BTreeSet<SpaceId>,
        whole: bool,
    ) -> HostResult<bool> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(false);
        };
        let space = self.core.space_id();
        // The catalog orders deliveries between the spaces of this host.
        sources.retain(|&source| source != space && !directory.elsewhere(source));
        let recorded = recorded(&mut self.application.rule_sources, &directory, space)?;
        let before = recorded.get(&rule).cloned().unwrap_or_default();
        if !whole {
            sources.extend(&before);
        }
        if sources == before {
            return Ok(false);
        }
        let added = !sources.is_subset(&before);
        directory
            .catalog
            .replace_rule_sources(space, &[(rule, sources.clone())].into())?;
        if sources.is_empty() {
            recorded.remove(&rule);
        } else {
            recorded.insert(rule, sources);
        }
        Ok(added)
    }

    /// Forgets what the rules read that no plan in this space has any more.
    /// Such a record causes at most one evaluation of the space.
    pub(super) fn forget_sources(
        &mut self,
        watching: &BTreeSet<([u8; 32], RuleId)>,
    ) -> HostResult<()> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(());
        };
        let space = self.core.space_id();
        let recorded = recorded(&mut self.application.rule_sources, &directory, space)?;
        let gone = recorded.keys().copied();
        let gone = gone.filter(|&(instance, rule, _)| !watching.contains(&(instance, rule)));
        let gone = gone.map(|rule| (rule, BTreeSet::new()));
        let gone = RuleSources::from_iter(gone);
        if !gone.is_empty() {
            directory.catalog.replace_rule_sources(space, &gone)?;
            recorded.retain(|rule, _| !gone.contains_key(rule));
        }
        Ok(())
    }
}
