//! Remembers the rules that have no event left to send, so that a commit
//! evaluates only the rules whose trigger query it can change.
use super::*;
use crate::exec_core::cursor::{markers, reachable};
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

/// The cut at which a trigger query had no event without a marker.
pub(in crate::directory) struct Settled {
    plan: PlanHash,
    cut: Cut,
    /// The relations whose rows decide the events.
    relations: BTreeSet<RelationId>,
    /// The last second in which every row of those relations is live.
    expiry: Option<i64>,
}

/// A rule of an instance, and the person whose rows or identity it reads.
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

/// Whether the rows of its relations decide the result of `query` for every
/// reader. Other operators read presence, another pattern, or an index that
/// can change without a commit. A query that skips rows omits the ones that
/// its reader may not see.
fn logged(query: &QueryDef) -> bool {
    query.row_set_mode == RowSetMode::Strict
        && query.nodes.iter().all(|node| {
            matches!(
                node.operator,
                Operator::Scan { .. }
                    | Operator::Input { .. }
                    | Operator::Lookup { .. }
                    | Operator::Filter { .. }
                    | Operator::Map { .. }
                    | Operator::Join { .. }
                    | Operator::Group { .. }
                    | Operator::Window { .. }
                    | Operator::Union { .. }
                    | Operator::Apply { .. }
                    | Operator::ApplyWithArguments { .. }
                    | Operator::Distinct { .. }
                    | Operator::PointRead { .. }
                    | Operator::CollectionPointRead { .. }
                    | Operator::Project { .. }
                    | Operator::Sort { .. }
                    | Operator::FirstRows { .. }
            )
        })
}

/// Whether `op` computes with its operands, or reads only rows that its query
/// declares. Others read a role, the members, an index, an outcome, or an
/// export of the instance that a row refers to.
fn computes(op: &Operation) -> bool {
    use Operation::*;
    match op {
        Library { op, .. } => match *op {
            LibraryOpId::JSON_PARSE | LibraryOpId::JSON_STRINGIFY => true,
            op => op.0 < LibraryOpId::TEXT_VERSION.0 && op.member_parts().is_none(),
        },
        Constant { .. }
        | Not { .. }
        | BoolEq { .. }
        | NumberArithmetic { .. }
        | IntArithmetic { .. }
        | DecimalArithmetic { .. }
        | NumberCompare { .. }
        | IntCompare { .. }
        | DecimalCompare { .. }
        | NumberNegate { .. }
        | IntNegate { .. }
        | DecimalNegate { .. }
        | Convert { .. }
        | RecordNew { .. }
        | RecordGet { .. }
        | RecordWith { .. }
        | OptionalNone
        | OptionalSome { .. }
        | OptionalIsSome { .. }
        | OptionalGet { .. }
        | UnionNew { .. }
        | UnionTag { .. }
        | UnionGet { .. }
        | EnumEq { .. }
        | ArrayNew { .. }
        | ArrayLen { .. }
        | ArrayGet { .. }
        | ArrayPush { .. }
        | ArraySet { .. }
        | ArraySlice { .. }
        | ArrayConcat { .. }
        | ArrayPop { .. }
        | ArrayShift { .. }
        | ArraySplice { .. }
        | ArrayReverse { .. }
        | ArrayFill { .. }
        | ArraySort { .. }
        | MapNew { .. }
        | MapGet { .. }
        | MapSet { .. }
        | MapHas { .. }
        | MapDelete { .. }
        | MapSize { .. }
        | MapEntries { .. }
        | MapClear { .. }
        | SetNew { .. }
        | SetAdd { .. }
        | SetHas { .. }
        | SetDelete { .. }
        | SetSize { .. }
        | SetValues { .. }
        | SetClear { .. }
        | RefEq { .. }
        | RowGet { .. }
        | RowExists { .. }
        | RowResolve { .. }
        | RowScan { .. }
        | RowSeek { .. }
        | FieldGet { .. }
        | Query { .. }
        | Issue { .. }
        | LocalGet { .. }
        | LocalSet { .. }
        | Block { .. }
        | If { .. }
        | Switch { .. }
        | Loop { .. }
        | Call { .. }
        | Copy { .. }
        | Null => true,
        _ => false,
    }
}

/// The relations that decide the events of `rule`, and whether they also
/// depend on who evaluates it. Returns `None` where anything else can decide
/// them: a clock, a wish, a response, or rows of another instance.
fn reads(
    plan: &ExecutablePlan,
    rule: RuleId,
    projected: &Projection,
) -> Option<(BTreeSet<RelationId>, bool)> {
    let definition = &plan.rules[&rule];
    let query = &plan.queries[&definition.query];
    // Every query that this one reads declares a subset of its inputs.
    let mut queries = plan.queries.values();
    if queries.any(|q| q.inputs.is_subset(&query.inputs) && !logged(q)) {
        return None;
    }
    let mut personal = query.viewer_dependent
        || matches!(
            definition.principal,
            RulePrincipal::Writer {
                scope: Scope::PerUser,
                ..
            }
        );
    let mut relations = BTreeSet::new();
    for input in &query.inputs {
        match input {
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => {
                relations.insert(*relation);
            }
            ViewInput::ThroughField { field, target } => {
                relations.extend([field.relation, *target]);
            }
            ViewInput::Binding { input } => {
                let field = projected.policy.inputs.get(input)?;
                let mut responses = plan.rules.keys();
                if plan.inputs[input].wish.is_some()
                    || projected.external_fields.contains(field)
                    || responses.any(|&id| {
                        commonfabric_core_exec::outbox::native::input(plan, id) == Some(*input)
                    })
                {
                    return None;
                }
                relations.insert(field.relation);
            }
            ViewInput::Viewer => personal = true,
            _ => return None,
        }
    }
    let functions = query.dependencies(plan).1;
    for id in reachable(plan, functions.iter().copied())? {
        let body = &plan.functions.get(id.0 as usize)?.body;
        if body.contains_op(|op| !computes(op)) {
            return None;
        }
    }
    relations.extend(markers(plan, functions)?);
    for relation in &relations {
        let definition = plan.relations.get(relation)?;
        if !matches!(definition.source, RelationSource::Stored)
            || projected.borrowed.contains(relation)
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
        Ok(self.reader.borrow_mut().read(|s| {
            let (generation, batch) = s.log_head()?;
            Ok(Cut {
                generation,
                batch,
                unlogged: s.unlogged_row_writes()?,
            })
        })?)
    }

    /// Whether `rule` has no event to send, because no batch since it last
    /// had none changed what its trigger query reads.
    pub(super) fn rule_settled(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        actor: PrincipalId,
        batches: &mut Batches,
    ) -> HostResult<bool> {
        let head = self.cut()?;
        let rules = &mut self.application.settled_rules;
        let Some((key, settled)) = [None, Some(actor)]
            .into_iter()
            .find_map(|person| rules.remove_entry(&(instance, rule, person)))
        else {
            return Ok(false);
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
            || settled.expiry.is_some_and(|end| end < time)
        {
            return Ok(false);
        }
        let lineage = installed.plan.header.lineage;
        for batch in from.batch + 1..=head.batch {
            let Some(changes) = batches.read(reader, head.generation, batch)? else {
                return Ok(false);
            };
            if changes
                .iter()
                .any(|key| key.lineage == lineage && settled.relations.contains(&key.relation))
            {
                return Ok(false);
            }
        }
        let settled = Settled {
            cut: head,
            ..settled
        };
        self.application.settled_rules.insert(key, settled);
        Ok(true)
    }

    /// Records that `rule` had no event to send at `cut`.
    pub(super) fn settle_rule(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        actor: PrincipalId,
        cut: Cut,
        projected: &Projection,
    ) -> HostResult<()> {
        let plan = &installed.plan;
        if installed.branch.is_some() {
            return Ok(());
        }
        let Some((relations, personal)) = reads(plan, rule, projected) else {
            return Ok(());
        };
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
                plan: installed.hash,
                cut,
                relations,
                expiry,
            },
        );
        Ok(())
    }
}
