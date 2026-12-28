//! Remembers the rules that have no event left to send, and those whose query
//! passes a bound, so that a commit evaluates only the rules whose trigger
//! query it can change.
use super::*;
use commonfabric_core_store::log::{PlaneRecord, read_batch};

/// The batches that one check reads before it evaluates the query instead.
const LIMIT: u64 = 64;

/// The rules that one space remembers. Forgetting them costs an evaluation.
const ENTRIES: usize = 4096;

/// How far the store had changed when an evaluation began.
#[derive(Clone, Copy)]
pub(super) struct Cut {
    generation: u64,
    batch: u64,
    /// The transactions that changed rows without a batch record.
    unlogged: u64,
}

/// The cut at which a trigger query had no event without a marker, or passed a
/// bound.
pub(in crate::directory) struct Settled {
    /// The bound that the query passed, if it did.
    outcome: Result<(), Failure>,
    plan: PlanHash,
    cut: Cut,
    /// The relations whose rows decide the events.
    relations: BTreeSet<RelationId>,
    /// The second of the evaluation.
    time: i64,
    /// The last second in which every row that was live then still is.
    expiry: Option<i64>,
}

impl Settled {
    /// Whether the same rows are live at `time` as in the evaluation. A clock
    /// that is set back makes an expired row live again.
    fn same_rows_live(&self, time: i64) -> bool {
        self.time <= time && self.expiry.is_none_or(|end| time <= end)
    }
}

/// A rule of an instance, and the person whose rows or identity it reads. A
/// session with limits is named by these limits.
pub(in crate::directory) type RuleKey = ([u8; 32], RuleId, Option<PrincipalId>);

/// The relations that each batch changed, for the batches that a scan has
/// read. `None` marks a batch that can change more than rows, or that the log
/// no longer holds.
#[derive(Default)]
pub(super) struct Batches(BTreeMap<u64, Option<BTreeSet<RelationKey>>>);

impl Batches {
    fn read(
        &mut self,
        reader: &mut binding::Reader,
        generation: u64,
        batch: u64,
    ) -> HostResult<Option<&BTreeSet<RelationKey>>> {
        if let std::collections::btree_map::Entry::Vacant(slot) = self.0.entry(batch) {
            let record = reader.read(|s| read_batch(s, generation, batch))?;
            slot.insert(
                record
                    .filter(|r| {
                        r.plane_records.iter().all(|p| {
                            matches!(p, PlaneRecord::ConsumedClaim { .. }) || p.edits_text()
                        })
                    })
                    .map(|r| r.prior_rows.iter().map(|row| row.relation).collect()),
            );
        }
        Ok(self.0[&batch].as_ref())
    }
}

/// The relations that decide the events of `rule`, and whether they also
/// depend on who evaluates it. Returns `None` where anything else can decide
/// them: a clock, a wish, a response, or rows of another instance.
fn relations(
    plan: &ExecutablePlan,
    rule: RuleId,
    projected: &Projection,
) -> Option<(BTreeSet<RelationId>, bool)> {
    let definition = &plan.rules[&rule];
    let reads = issues::reads(plan, definition.query)?;
    let mut relations = reads.relations;
    for input in reads.inputs {
        let field = projected.policy.inputs.get(&input)?;
        if projected.external_fields.contains(field) {
            return None;
        }
        relations.insert(field.relation);
    }
    let mut personal = reads.viewer
        || matches!(
            definition.principal,
            RulePrincipal::Writer {
                scope: Scope::PerUser,
                ..
            }
        );
    for relation in &relations {
        let definition = plan.relations.get(relation)?;
        if !matches!(definition.source, RelationSource::Stored)
            || projected.borrowed.contains_key(relation)
        {
            return None;
        }
        match definition.scope {
            Scope::PerSpace => {}
            Scope::PerUser => personal = true,
            Scope::PerSession => return None,
        }
    }
    Some((relations, personal))
}

impl Live {
    pub(super) fn cut(&self) -> HostResult<Cut> {
        let (generation, batch) = self.reader.borrow_mut().read(|s| s.log_head())?;
        Ok(Cut {
            generation,
            batch,
            unlogged: self.core.store().unlogged_row_writes(),
        })
    }

    /// Whether `rule` has nothing to do, because no batch since its last
    /// evaluation changed what its trigger query reads. Returns the outcome of
    /// that evaluation, which another one would repeat.
    pub(super) fn rule_settled(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        actor: PrincipalId,
        batches: &mut Batches,
    ) -> HostResult<Option<Result<(), Failure>>> {
        let head = self.cut()?;
        let rules = &mut self.application.settled_rules;
        let Some((key, settled)) = [None, Some(actor)]
            .into_iter()
            .find_map(|person| rules.remove_entry(&(instance, rule, person)))
        else {
            return Ok(None);
        };
        let reader = &mut *self.reader.borrow_mut();
        let from = settled.cut;
        let time = (now() / 1000) as i64;
        if installed.branch.is_some()
            || settled.plan != installed.hash
            || from.generation != head.generation
            || from.unlogged != head.unlogged
            || from.batch > head.batch
            || head.batch - from.batch > LIMIT
            || !settled.same_rows_live(time)
        {
            return Ok(None);
        }
        let lineage = installed.plan.header.lineage;
        for batch in from.batch + 1..=head.batch {
            let Some(changes) = batches.read(reader, head.generation, batch)? else {
                return Ok(None);
            };
            if changes
                .iter()
                .any(|key| key.lineage == lineage && settled.relations.contains(&key.relation))
            {
                return Ok(None);
            }
        }
        let settled = Settled {
            cut: head,
            ..settled
        };
        let outcome = settled.outcome;
        self.application.settled_rules.insert(key, settled);
        Ok(Some(outcome))
    }

    /// Records that `rule` had no event to send at `cut`, or that its query
    /// passed a bound there.
    pub(super) fn settle_rule(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        actor: PrincipalId,
        (cut, outcome): (Cut, Result<(), Failure>),
        projected: &Projection,
    ) -> HostResult<()> {
        let plan = &installed.plan;
        if installed.branch.is_some() {
            return Ok(());
        }
        let Some((relations, personal)) = relations(plan, rule, projected) else {
            return Ok(());
        };
        let personal = personal || names_limits(&actor.0);
        let time = projected.policy.time as i64;
        let expiry = self.reader.borrow_mut().read(|s| {
            let mut first: Option<i64> = None;
            for &relation in &relations {
                let key = RelationKey {
                    lineage: plan.header.lineage,
                    relation,
                };
                if s.relations().contains(&key) {
                    let next = s.next_expiry(key, time.saturating_sub(1))?;
                    first = first.into_iter().chain(next).min();
                }
            }
            Ok(first)
        })?;
        let rules = &mut self.application.settled_rules;
        if rules.len() >= ENTRIES {
            rules.clear();
        }
        rules.insert(
            (instance, rule, personal.then_some(actor)),
            Settled {
                outcome,
                plan: installed.hash,
                cut,
                relations,
                time,
                expiry,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_skipped_only_while_the_same_rows_are_live() {
        let settled = |expiry| Settled {
            outcome: Ok(()),
            plan: PlanHash([0; 32]),
            cut: Cut {
                generation: 1,
                batch: 1,
                unlogged: 0,
            },
            relations: BTreeSet::new(),
            time: 100,
            expiry,
        };
        for (expiry, time, live) in [
            (None, 100, true),
            (None, 200, true),
            (None, 99, false),
            (Some(150), 150, true),
            (Some(150), 151, false),
            (Some(150), 99, false),
        ] {
            assert_eq!(
                settled(expiry).same_rows_live(time),
                live,
                "{expiry:?} {time}"
            );
        }
    }
}
