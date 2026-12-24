//! Keeps the other spaces that each trigger query reads in the catalog, so that
//! a commit in one of them evaluates the rule while nobody has a page open.
use super::*;
use crate::directory::{catalog::RuleSources, create::Shared};
use crate::exec_core::PublishedSpaceHead;
use crate::interconnect::GateRefusal;
use commonfabric_core_ir::plan::{RuleDef, ViewInput};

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

/// Whether the trigger query of `rule` can read other spaces for each person
/// that the rule runs as, because it reads values that a person has for
/// themself.
pub(super) fn by_person(
    plan: &ExecutablePlan,
    rule: &RuleDef,
    policy: &client::BrowserPolicy,
) -> bool {
    let shared = |relation: &RelationId| {
        let relation = plan.relations.get(relation);
        relation.is_some_and(|relation| relation.scope == Scope::PerSpace)
    };
    let field = |field: &FieldUse| {
        let scope = plan.interface.field_scopes.get(field);
        shared(&field.relation) && scope.is_none_or(|&scope| scope == Scope::PerSpace)
    };
    let binding =
        |input: &commonfabric_core_ir::plan::InputId| policy.inputs.get(input).is_some_and(field);
    let same_for_all = |input: &ViewInput| match input {
        ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => shared(relation),
        ViewInput::ThroughField {
            field: use_,
            target,
        } => field(use_) && shared(target),
        ViewInput::Binding { input } | ViewInput::MirrorPosition { input } => binding(input),
        ViewInput::BindingRelation { input, relation } => binding(input) && shared(relation),
        ViewInput::Viewer => false,
        // A query lists an override for each field of a row type, also for those
        // that it does not read. A call for everybody cannot read a field that
        // each person has for themself (LANG-136).
        ViewInput::Override { .. } | ViewInput::Members { .. } | ViewInput::View { .. } => true,
        ViewInput::PolicyPosition
        | ViewInput::GrantPosition
        | ViewInput::CurrentDate
        | ViewInput::TimeBucket { .. } => true,
    };
    firing::personal(&rule.principal)
        && plan
            .queries
            .get(&rule.query)
            .is_none_or(|query| query.viewer_dependent || !query.inputs.iter().all(same_for_all))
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
    /// Whether `actor` may read each of `spaces`. Somebody else can reach more
    /// spaces through one that `actor` may not read.
    pub(super) fn may_read_all(&self, actor: PrincipalId, spaces: &BTreeSet<SpaceId>) -> bool {
        let Some(directory) = self.application.directory.upgrade() else {
            return false;
        };
        spaces.iter().all(|&space| {
            let head = directory.heads.get(space);
            head.is_none_or(|head| head.roles.role(actor).is_some_and(Role::can_read))
        })
    }

    /// Records that the trigger query of a rule read `sources`. If the
    /// evaluation was not `whole`, the query can read more than these. Returns
    /// those that were not recorded before.
    pub(super) fn record_sources(
        &mut self,
        rule: RuleKey,
        mut sources: BTreeSet<SpaceId>,
        whole: bool,
    ) -> HostResult<BTreeSet<SpaceId>> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(BTreeSet::new());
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
            return Ok(BTreeSet::new());
        }
        let added = &sources - &before;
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

    /// Queues another evaluation of the rules here for each space that a trigger
    /// query has to read again, as if that space had changed now. These are the
    /// `occupied` spaces, and those of the spaces `added` to the record that
    /// changed after the query read them: that commit found no rule to run. The
    /// same holds for a commit in a space that the query could not read, if the
    /// record did not have that space. For the others that were `added`, the
    /// catalog gets the cut that was read. Each has the writer and the depth of
    /// the evaluation here.
    pub(super) fn evaluate_later(
        &self,
        added: &BTreeSet<SpaceId>,
        occupied: &BTreeSet<SpaceId>,
        chain: (&RuleWriter, u32),
    ) -> HostResult<()> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(());
        };
        let space = self.core.space_id();
        for &source in added.union(occupied).filter(|&&source| source != space) {
            let head = directory.heads.get(source);
            let position = |head: Arc<PublishedSpaceHead>| {
                let p = head.root.positions();
                (p.generation, p.space_position)
            };
            let read = self.application.observed.borrow().get(&source).cloned();
            // A space without a head can have changed, so its rules run once more.
            let changed = read.as_ref().is_some_and(|read| {
                let same = head.as_ref().map(|head| read.cut.is_head(head));
                same != Some(true)
            });
            if !occupied.contains(&source) && !changed {
                if let Some(head) = head.filter(|_| read.is_some()) {
                    let cut = position(head);
                    directory.catalog.first_rule_cut(space, source, cut)?;
                }
                continue;
            }
            let last = match directory.admit_local(source) {
                Ok(_permit) => directory.last_cut(source),
                // The rules run once the sealed space is open again. Nothing here
                // opens its files until then, so without a head they run for the
                // cut that was read, or for the first one of all.
                Err(GateRefusal::GateClosed { current: Some(_) })
                    if changed
                        || read.is_none()
                            && (added.contains(&source)
                                || !directory.catalog.watching_rules(source)?.contains(&space)) =>
                {
                    let read = read.map_or(Some((0, 0)), |read| {
                        let position = read.cut.space_position()?;
                        Some((read.basis.generation, position))
                    });
                    let Some(cut) = head.map(position).or(read) else {
                        continue;
                    };
                    Ok(cut)
                }
                // A space that has left the server has no changes for them, and
                // they run without one that was sealed before (VIEW-95).
                Err(_) => continue,
            };
            let (generation, position) = match last {
                Ok(cut) => cut,
                // The rules here do not depend on a damaged space.
                Err(error) => {
                    crate::auth::log_error("Cannot evaluate the rules that read a space", error);
                    continue;
                }
            };
            let cut = RuleCut {
                source,
                generation,
                position,
            };
            let id = directory.catalog.queue_later(space, cut, chain)?;
            directory.watch_run(space, (id, cut), self.application.writer.upgrade());
        }
        Ok(())
    }

    /// Forgets what the rules read that no plan in this space has any more. The
    /// plans of the instances in `unknown` could not be read. A record that is
    /// left causes at most one evaluation of the space.
    pub(super) fn forget_sources(
        &mut self,
        watching: &BTreeSet<([u8; 32], RuleId)>,
        unknown: &BTreeSet<[u8; 32]>,
    ) -> HostResult<()> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(());
        };
        let space = self.core.space_id();
        let recorded = recorded(&mut self.application.rule_sources, &directory, space)?;
        let gone = recorded.keys().copied();
        let gone = gone.filter(|(instance, rule, _)| {
            !unknown.contains(instance) && !watching.contains(&(*instance, *rule))
        });
        let gone = gone.map(|rule| (rule, BTreeSet::new()));
        let gone = RuleSources::from_iter(gone);
        if !gone.is_empty() {
            directory.catalog.replace_rule_sources(space, &gone)?;
            recorded.retain(|rule, _| !gone.contains_key(rule));
        }
        Ok(())
    }
}
