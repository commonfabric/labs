//! Finds the readers that the owner of a list declares, for a plan that reads the
//! list and that is not the owner's own version (LIFE-100).

use super::inputs;
use crate::{
    exec_core,
    plans::verified::{Declared, SpacePlans},
};
use commonfabric_core_exec::{
    World,
    space_instance::{
        SpaceInstance,
        following::{executable_bytes, plan_lock_in},
    },
};
use commonfabric_core_ir::plan::{ExecutablePlan, FieldId, PlanHash, PolicyDef, RelationId};
use commonfabric_core_kernel::{Label, LabelDictionary};
use commonfabric_core_store::{
    binding::{Result, Snapshot},
    instances::Instance,
    labels::LabelStore,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// The presence of a row, or one of its fields.
type Part = Option<FieldId>;

/// The rules for each part of a relation. A part without a list has rules that
/// this server cannot read.
pub(crate) type Rules = BTreeMap<Part, Option<Vec<(PlanHash, PolicyDef)>>>;

/// The owner's plan, the number of versions before it, the plan that reads, and
/// the relation. A version never changes, so the rules for a key stay the same.
pub(crate) type Key = (PlanHash, usize, PlanHash, RelationId);

/// The readers that the versions of a relation's owner declare, where the plan that
/// reads the relation does not. That plan can be an earlier version: an instance
/// keeps its version and can have a list of another one, and a branch keeps the
/// versions that it was made with.
#[derive(Default)]
pub(crate) struct OwnerReaders {
    rows: Option<Label>,
    fields: BTreeMap<FieldId, Label>,
}

/// Collects the rules for the parts that one plan reads from the versions of the
/// owner, the latest first.
struct Search {
    relation: RelationId,
    /// The parts that no version so far has.
    missing: BTreeSet<Part>,
    rules: Rules,
}

impl Search {
    /// Returns nothing if `reads` does not have the relation.
    fn new(reads: &ExecutablePlan, relation: RelationId) -> Option<Self> {
        let fields = reads.relations.get(&relation)?.fields.keys();
        Some(Self {
            relation,
            missing: fields.copied().map(Some).chain([None]).collect(),
            rules: Rules::new(),
        })
    }

    /// Adds the rules of the next version. The rows are under those of the latest
    /// version that has the relation. A field that this version no longer has is
    /// also under those of the last version that had it, because a branch can restore
    /// a value of it from the log.
    fn visit(&mut self, source: PlanHash, version: Option<&ExecutablePlan>) {
        let Some(plan) = version else {
            // This version can have rules that nobody can see here.
            let unknown = std::mem::take(&mut self.missing);
            self.rules.extend(unknown.into_iter().map(|p| (p, None)));
            return;
        };
        let Some(def) = plan.relations.get(&self.relation) else {
            return;
        };
        let latest = self.rules.is_empty();
        let (relation, rules) = (self.relation, &mut self.rules);
        self.missing.retain(|&part| {
            let has = part.is_none_or(|field| def.fields.contains_key(&field));
            if has || latest {
                let known = rules.entry(part).or_insert_with(|| Some(vec![]));
                let found = declared(plan, relation, part);
                *known = known.take().zip(found).map(|(mut known, found)| {
                    for rule in found {
                        if !known.iter().any(|(_, def)| *def == rule) {
                            known.push((source, rule));
                        }
                    }
                    known
                });
            }
            !has
        });
    }

    /// Leaves out the rules that `reads` has as well.
    fn finish(mut self, reads: &ExecutablePlan) -> Rules {
        self.rules.retain(|&part, rules| {
            let own = declared(reads, self.relation, part);
            match (rules, own) {
                (Some(rules), Some(own)) => rules.iter().map(|(_, rule)| rule).ne(&own),
                _ => true,
            }
        });
        self.rules
    }
}

/// The rules of `plan` about who may read a part of a relation. A field that the
/// plan does not have still has those of its relation. Returns nothing if the plan
/// does not hold a rule that it names.
fn declared(plan: &ExecutablePlan, relation: RelationId, part: Part) -> Option<Vec<PolicyDef>> {
    let def = plan.relations.get(&relation)?;
    let row = &def.policies;
    let floor = part.and_then(|field| def.fields.get(&field)?.floor);
    let fields = part.and(row.declared_floor);
    let mut rules: Vec<PolicyDef> = vec![];
    for id in [row.existence, row.write_ceiling, fields, floor]
        .into_iter()
        .flatten()
    {
        let rule = plan.policies.get(&id)?;
        if !rules.contains(rule) {
            rules.push(rule.clone());
        }
    }
    Some(rules)
}

impl OwnerReaders {
    /// Resolves the rules of the owner for one reader. `reads` is the plan that
    /// reads the relation. A rule that cannot be resolved withholds its part from
    /// everyone.
    pub fn resolve(
        (snapshot, core): (&Snapshot<'_>, Option<&SpaceInstance>),
        plans: &SpacePlans,
        (owner, relation): (&Instance, RelationId),
        (hash, reads): (PlanHash, &ExecutablePlan),
        reader: &str,
        labels: &mut LabelStore,
        mut depends: impl FnMut([u8; 32]),
    ) -> Result<Self> {
        if owner.plan == hash {
            return Ok(Self::default());
        }
        let Some(mut search) = Search::new(reads, relation) else {
            return Ok(Self::default());
        };
        let version = |hash| -> Result<Option<Declared>> {
            let bytes = executable_bytes(snapshot, hash)?;
            Ok(bytes.and_then(|bytes| plans.declared_in_snapshot(hash, &bytes)))
        };
        let current = version(owner.plan)?;
        search.visit(owner.plan, current.as_deref());
        let rules = if search.missing.is_empty() {
            Arc::new(search.finish(reads))
        } else if let Some((position, earlier)) =
            core.and_then(|c| c.versions_before(owner.lineage, owner.plan))
        {
            let key = (owner.plan, position, hash, relation);
            plans.owner_rules(key, || -> Result<_> {
                for earlier in earlier {
                    // Its rules for the rest are those that `reads` has.
                    if earlier == hash || search.missing.is_empty() {
                        break;
                    }
                    search.visit(earlier, version(earlier)?.as_deref());
                }
                Ok(search.finish(reads))
            })?
        } else {
            // A replay can lack the history of the owner. Withhold only the
            // parts whose rules would have to come from that history.
            search.visit(owner.plan, None);
            Arc::new(search.finish(reads))
        };
        if rules.is_empty() {
            return Ok(Self::default());
        }
        // A retained field can still use a role that the owner no longer
        // declares. Locate that list with the declaring version's lock, and
        // read the retained bindings and rows in this snapshot. Only the
        // declarations are cached.
        let mut sources = BTreeSet::new();
        for (source, rule) in rules.values().flatten().flatten() {
            if inputs::names_role(rule) {
                sources.insert(*source);
            }
        }
        let mut roles = BTreeMap::new();
        if !sources.is_empty() {
            let bindings = snapshot.bindings(owner.id)?;
            let mut read = |source, plan: &ExecutablePlan| -> Result<_> {
                let lenders = inputs::lenders(plan, &bindings);
                for lender in &lenders {
                    depends(*lender.as_bytes());
                }
                let lock = plan_lock_in(snapshot, source)?;
                let lock = inputs::role_lock(plan, lock.as_deref());
                let present = inputs::Present::stored(
                    snapshot,
                    plan,
                    lock.as_ref(),
                    owner.id,
                    &bindings,
                    &lenders,
                )?;
                let policies = plan.policies.values().collect::<Vec<_>>();
                inputs::policy_roles(
                    snapshot,
                    labels,
                    &policies,
                    &bindings,
                    &present,
                    version,
                    &mut depends,
                )
            };
            let live = if let Some(current) = current.as_deref().filter(|p| inputs::uses_roles(p)) {
                read(owner.plan, current)?
            } else {
                BTreeMap::new()
            };
            let lock = if sources.iter().any(|source| *source != owner.plan) {
                inputs::stored_lock(plan_lock_in(snapshot, owner.plan)?.as_deref())
            } else {
                None
            };
            for source in sources {
                let mut found = BTreeMap::new();
                if source != owner.plan
                    && let Some(plan) = version(source)?
                {
                    found = read(source, &plan)?;
                    if let Some(current) = current.as_deref() {
                        inputs::keep_visible_roles(current, lock.as_ref(), &bindings, &mut found);
                    } else {
                        found.clear();
                    }
                }
                // A role still in use follows the live owner even if it has
                // become private or unavailable.
                found.extend(live.clone());
                roles.insert(source, inputs::people(found));
            }
        }
        let empty = BTreeMap::new();
        let resolve = |rules: &[(PlanHash, PolicyDef)]| {
            let mut label = Label::default();
            for (source, rule) in rules {
                let readers =
                    exec_core::audience(rule, reader, roles.get(source).unwrap_or(&empty)).ok()?;
                label.confidentiality.extend(readers.confidentiality);
            }
            Some(label)
        };
        let mut readers = Self::default();
        for (&part, rules) in &*rules {
            // Nobody satisfies a clause without alternatives.
            let label = rules.as_deref().and_then(resolve).unwrap_or(Label {
                confidentiality: vec![vec![]],
                integrity: vec![],
            });
            if label.confidentiality.is_empty() {
                continue;
            }
            match part {
                Some(field) => {
                    readers.fields.insert(field, label);
                }
                None => readers.rows = Some(label),
            }
        }
        Ok(readers)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_none() && self.fields.is_empty()
    }

    pub fn labels(&self) -> impl Iterator<Item = &Label> {
        self.rows.iter().chain(self.fields.values())
    }

    /// Adds the readers to what the plan of `world` declares for `relation`.
    pub fn restrict(
        &self,
        relation: RelationId,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        if let Some(readers) = &self.rows {
            let readers = labels.intern(readers.clone()).ok()?;
            let declared = world.existence.get(&relation)?;
            let joined = labels.join_ids(declared, &readers).ok()?;
            world.existence.insert(relation, joined);
        }
        for (&field, readers) in &self.fields {
            let declared = world.field_labels.get(&(relation, field))?;
            let readers = labels.intern(readers.clone()).ok()?;
            let joined = labels.join_ids(declared, &readers).ok()?;
            world.field_labels.insert((relation, field), joined);
        }
        Some(())
    }
}

#[cfg(test)]
#[path = "owner_readers/tests.rs"]
mod tests;
