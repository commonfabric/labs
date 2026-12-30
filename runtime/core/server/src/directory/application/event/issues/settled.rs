//! Remembers what each trigger query has already looked at, so that a commit
//! evaluates only the rules, and in a long list only the rows, whose events it
//! can change.
use super::*;
use commonfabric_core_exec::issues::{PendingRows, Turn};
use commonfabric_core_store::log::{PlaneRecord, PriorRowState, batch_changes};

/// The batches that one check reads before it evaluates the query instead.
const LIMIT: u64 = 256;

/// Beyond this many row visits, take a turn over the list instead of
/// reconstructing the changes since the last evaluation.
const ROW_VISITS: usize = 4096;

/// The rules that one space remembers. Forgetting them costs an evaluation.
const ENTRIES: usize = 4096;

/// How far the store had changed when an evaluation began.
#[derive(Clone, Copy)]
pub(super) struct Cut {
    generation: u64,
    pub(super) batch: u64,
    /// The transactions that changed rows without a batch record.
    unlogged: u64,
}

/// What is known of a trigger query at a cut. It had no event without a marker
/// then, or passed a bound. In a list whose rows take turns, `rows` names the
/// ones for which that is not yet known.
pub(in crate::directory) struct Settled {
    /// The bound that the query passed, if it did.
    outcome: Result<(), Failure>,
    plan: PlanHash,
    cut: Cut,
    /// The relations whose rows decide the events, or `None` where anything else
    /// can decide them too.
    relations: Option<BTreeSet<RelationId>>,
    /// The second of the evaluation.
    time: i64,
    /// The last second in which every row that was live then still is.
    expiry: Option<i64>,
    rows: Option<Rows>,
}

/// The causes that go around a list at the same time before the record of them
/// is dropped, which costs each of them a new start.
const ROUNDS: usize = 64;

/// The part of its time that a space gives to the later turns of a list.
const PAUSE: u32 = 10;

/// How far the rows of a list have had their turns.
struct Rows {
    list: RelationId,
    /// Whether a change of one row can change the events of others too, because
    /// they refer to it or share a value that is computed from the list.
    linked: bool,
    after: After,
    /// The rows that each cause still has to evaluate.
    rounds: BTreeMap<Cause, Round>,
    /// Rows that the next evaluation takes, whatever causes it. A person can become
    /// able to read a row without a change to it, and the cause that sends the
    /// event of a row can still have to look at it.
    again: BTreeSet<Id>,
    /// Rows with a request that is not sent. The key of a request is final only
    /// once it is sent.
    unsent: BTreeSet<Id>,
    /// The time in milliseconds from which an evaluation takes them.
    send_at: u64,
    /// The relations of responses, and the rows that looked up each response.
    responses: (BTreeSet<RelationId>, BTreeMap<Id, BTreeSet<Id>>),
    /// The reverse index lets a row change its requests without a scan.
    requested: BTreeMap<Id, BTreeSet<Id>>,
    /// The time in milliseconds at which the next turn of a round may start.
    resume_at: u64,
}

impl Rows {
    fn forget_responses(&mut self, row: Id) {
        if let Some(responses) = self.requested.remove(&row) {
            for response in responses {
                if let Some(asked) = self.responses.1.get_mut(&response) {
                    asked.remove(&row);
                    if asked.is_empty() {
                        self.responses.1.remove(&response);
                    }
                }
            }
        }
    }
}

/// Where the next turn of a list goes on, among its common rows and the others.
pub(super) type After = [Option<Id>; 2];

/// The rows that one cause still has to evaluate. Only the cause that pinned an
/// event sends it, so each cause goes around the list on its own.
struct Round {
    writer: RuleWriter,
    /// `None` stands for the whole list.
    unreached: Option<PendingRows>,
    /// The rows with an event that waits for its allowance or for a space.
    held: BTreeSet<Id>,
}

impl Round {
    fn new(writer: &RuleWriter) -> Self {
        Self {
            writer: writer.clone(),
            unreached: Some(PendingRows::default()),
            held: BTreeSet::new(),
        }
    }
}

/// Why a rule is evaluated.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Cause {
    /// The batch of a commit.
    Commit(u64),
    /// A pending rule of the directory.
    Rule(i64),
    Read(PrincipalId),
}

/// What an evaluation has to do.
pub(super) enum Due {
    /// Nothing, because it would repeat this outcome.
    Nothing(Result<(), Failure>),
    /// Evaluate these rows, or everything where the query has no list whose rows
    /// take turns. The state goes back to [`Live::settle_turn`].
    Rows(Turn, Option<Box<Settled>>),
}

/// What a turn found, for the record.
pub(super) struct Taken {
    pub cut: Cut,
    pub left: Turn,
    pub responses: BTreeMap<Id, BTreeSet<Id>>,
    pub evaluated: BTreeSet<Id>,
    /// The rows that any later evaluation has to take again.
    pub again: BTreeSet<Id>,
    /// The rows with a request that had no answer and was not sent before.
    pub unsent: BTreeSet<Id>,
    pub elapsed: std::time::Duration,
}

impl Settled {
    /// Whether the same rows are live at `time` as in the evaluation. A clock
    /// that is set back makes an expired row live again.
    fn same_rows_live(&self, time: i64) -> bool {
        self.time <= time && self.expiry.is_none_or(|end| time <= end)
    }
}

/// A rule of an instance, and the person whose rows or identity it reads.
pub(in crate::directory) type RuleKey = ([u8; 32], RuleId, Option<PrincipalId>);

/// A session with limits can see fewer rows than its person. Its rules
/// consult only the record made under those same limits.
fn readers(actor: PrincipalId) -> impl Iterator<Item = Option<PrincipalId>> {
    [None, Some(actor)]
        .into_iter()
        .filter(move |person| person.is_some() || !names_limits(&actor.0))
}

/// The changed rows of each relation, with the owner that a row had before.
type Changes = BTreeMap<RelationKey, BTreeMap<Id, Option<[u8; 32]>>>;

/// The rows that each batch changed, for the batches that a scan has read.
/// `None` marks a batch that can change more than rows, or that the log no
/// longer holds.
#[derive(Default)]
pub(super) struct Batches(BTreeMap<u64, Option<Changes>>);

impl Batches {
    fn read(
        &mut self,
        reader: &mut binding::Reader,
        generation: u64,
        batch: u64,
        remaining: &mut usize,
    ) -> HostResult<Option<&Changes>> {
        if let std::collections::btree_map::Entry::Vacant(slot) = self.0.entry(batch) {
            // The log also holds replay inputs. Skip oversized records before
            // decoding them, and remember that this batch needs a full turn.
            const MAX_RECORD: usize = 1024 * 1024;
            let record = reader.read(|s| batch_changes(s, generation, batch, MAX_RECORD))?;
            if let Some(record) = &record {
                if record.prior_rows.len() > ROW_VISITS {
                    slot.insert(None);
                    return Ok(None);
                }
                if record.prior_rows.len() > *remaining {
                    return Ok(None);
                }
            }
            slot.insert(
                record
                    .filter(|r| {
                        r.plane_records.iter().all(|p| {
                            matches!(p, PlaneRecord::ConsumedClaim { .. }) || p.edits_text()
                        })
                    })
                    .map(|r| {
                        let mut changes = Changes::new();
                        for row in &r.prior_rows {
                            let rows = changes.entry(row.relation).or_default();
                            let owner = match &row.prior {
                                PriorRowState::Existed(row) => Some(row.prior_header.owner),
                                PriorRowState::Absent => None,
                            };
                            rows.insert(Id::from_bytes(row.id), owner);
                        }
                        changes
                    }),
            );
        }
        let changes = self.0[&batch].as_ref();
        if let Some(changes) = changes {
            for rows in changes.values() {
                let Some(left) = remaining.checked_sub(rows.len()) else {
                    return Ok(None);
                };
                *remaining = left;
            }
        }
        Ok(changes)
    }
}

/// The relations that decide the events of `rule`, and whether they also
/// depend on who evaluates it. Returns `None` where anything else can decide
/// them: a clock, a wish, or rows of another instance.
fn relations(
    plan: &ExecutablePlan,
    rule: RuleId,
    projected: &Projection,
) -> Option<(issues::Reads, bool)> {
    let definition = &plan.rules[&rule];
    let mut reads = issues::reads(plan, definition.query)?;
    for input in &reads.inputs {
        let field = projected.policy.inputs.get(input)?;
        if projected.external_fields.contains(field) {
            return None;
        }
        reads.relations.insert(field.relation);
        // The value of an input is the same for every row.
        reads.referenced.insert(field.relation);
    }
    let mut personal = reads.viewer || is_personal(definition);
    for relation in &reads.relations {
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
    Some((reads, personal))
}

fn is_personal(rule: &RuleDef) -> bool {
    matches!(
        rule.principal,
        RulePrincipal::Writer {
            scope: Scope::PerUser,
            ..
        }
    )
}

impl Settled {
    /// The rows of the list that `changes` can give another event, or `None` if
    /// that can be any row. A query without such a list has no rows to name.
    fn touched(
        &self,
        reader: &mut binding::Reader,
        plan: &ExecutablePlan,
        changes: &Changes,
        found: &mut BTreeSet<Id>,
        remaining: &mut usize,
    ) -> HostResult<Option<()>> {
        let Some(relations) = &self.relations else {
            return Ok(None);
        };
        for (key, changed) in changes {
            if key.lineage != plan.header.lineage || !relations.contains(&key.relation) {
                continue;
            }
            let Some(rows) = &self.rows else {
                return Ok(None);
            };
            if key.relation == rows.list {
                if rows.linked {
                    return Ok(None);
                }
                found.extend(changed.keys());
            } else if rows.responses.0.contains(&key.relation) {
                let asked = changed.keys().filter_map(|id| rows.responses.1.get(id));
                for owners in asked {
                    let Some(left) = remaining.checked_sub(owners.len()) else {
                        return Ok(None);
                    };
                    *remaining = left;
                    found.extend(owners);
                }
            } else if (plan.rules.get(&RuleId(key.relation.0)))
                .is_some_and(|rule| matches!(rule.principal, RulePrincipal::Writer { .. }))
            {
                // A marker names the row whose call sent the event. It goes with
                // that row, and then the log still names the row.
                let list = RelationKey {
                    relation: rows.list,
                    ..*key
                };
                let removed = changes.get(&list);
                for (id, prior) in changed {
                    let owner = reader.read(|s| {
                        let marker = s.get(*key, id.as_bytes())?;
                        Ok(marker.map(|marker| marker.owner).or(*prior))
                    })?;
                    // The batch that removed a marker since is one of the later ones.
                    let Some(owner) = owner else { continue };
                    let id = Id::from_bytes(owner);
                    if !removed.is_some_and(|rows| rows.contains_key(&id))
                        && reader.read(|s| s.get(list, &owner))?.is_none()
                    {
                        return Ok(None);
                    }
                    found.insert(id);
                }
            } else {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }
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

    /// Returns what `rule` has to evaluate for `cause`. Only the `first` pass of
    /// an evaluation takes the rows that earlier turns left. The rows that had no
    /// turn yet also wait until the pause after the last turn is over. `resumes`
    /// names the row where a cause goes on that has rows left from before the
    /// record was dropped. `later` are the rows with an event that this pass can
    /// send.
    pub(super) fn rule_due(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        (writer, cause, actor): (&RuleWriter, Cause, PrincipalId),
        (first, resumes): (bool, Option<After>),
        mut later: BTreeSet<Id>,
        batches: &mut Batches,
    ) -> HostResult<Due> {
        let everything = Turn {
            rows: None,
            after: resumes.unwrap_or_default(),
        };
        let everything = Due::Rows(everything, None);
        let time = self.issue_now();
        let head = self.cut()?;
        let rules = &mut self.application.settled_rules;
        let Some((key, mut settled)) =
            readers(actor).find_map(|person| rules.remove_entry(&(instance, rule, person)))
        else {
            return Ok(everything);
        };
        let from = std::mem::replace(&mut settled.cut, head);
        if installed.branch.is_some()
            || settled.plan != installed.hash
            || from.generation != head.generation
        {
            return Ok(everything);
        }
        let is_new = (settled.rows.as_ref()).is_none_or(|rows| !rows.rounds.contains_key(&cause));
        let mut found = BTreeSet::new();
        // Where rows alone do not decide the events, a new cause starts over, and
        // a round goes on as it began.
        let goes_on = settled.relations.is_none() && !is_new && first;
        let mut known = goes_on
            || settled.relations.is_some()
                && from.unlogged == head.unlogged
                && from.batch <= head.batch
                && head.batch - from.batch <= LIMIT
                && settled.same_rows_live((time / 1000) as i64);
        if known && !goes_on {
            let reader = &mut *self.reader.borrow_mut();
            let mut remaining = ROW_VISITS;
            for batch in from.batch + 1..=head.batch {
                known = match batches.read(reader, head.generation, batch, &mut remaining)? {
                    Some(changes) => settled
                        .touched(reader, &installed.plan, changes, &mut found, &mut remaining)?
                        .is_some(),
                    None => false,
                };
                if !known {
                    break;
                }
            }
        }
        let Some(rows) = &mut settled.rows else {
            if !known {
                return Ok(everything);
            }
            let outcome = settled.outcome;
            self.application.settled_rules.insert(key, settled);
            return Ok(Due::Nothing(outcome));
        };
        if is_new && rows.rounds.len() >= ROUNDS {
            return Ok(everything);
        }
        let round = rows.rounds.get(&cause);
        let short = round.is_none_or(|round| {
            let unreached = round.unreached.as_ref();
            unreached.is_some_and(PendingRows::is_empty)
        });
        if known {
            // A deleted row has no next turn. A row that is still present keeps
            // all its dependencies until its turn, even if one answer just came.
            let list = RelationKey {
                lineage: installed.plan.header.lineage,
                relation: rows.list,
            };
            for &row in &found {
                if rows.requested.contains_key(&row)
                    && self
                        .reader
                        .borrow_mut()
                        .read(|s| s.get(list, row.as_bytes()))?
                        .is_none()
                {
                    rows.forget_responses(row);
                }
            }
            // The last change of a row decides whose event it is.
            for (_, round) in rows.rounds.iter_mut().filter(|(other, _)| **other != cause) {
                if let Some(unreached) = &mut round.unreached {
                    for row in &found {
                        unreached.remove(row);
                    }
                }
            }
        } else {
            // One round over the whole list is enough for one writer.
            for round in rows.rounds.values_mut().filter(|r| r.writer == *writer) {
                round.unreached = Some(PendingRows::default());
            }
            rows.responses.1.clear();
            rows.requested.clear();
            rows.again.clear();
            rows.unsent.clear();
            settled.relations = None;
        }
        // Another act or read of this person can take over a held event
        // when its session ends. Keep the pin until issue_writers decides.
        if first && is_personal(&installed.plan.rules[&rule]) {
            for (other, round) in &rows.rounds {
                if *other != cause {
                    found.extend(&round.held);
                }
            }
        }
        let round = (rows.rounds.entry(cause)).or_insert_with(|| Round::new(writer));
        if !known || is_new && resumes.is_some() {
            round.unreached = None;
        }
        let takes = if first {
            is_new || time >= rows.resume_at
        } else {
            !known && short
        };
        found.append(&mut later);
        if first {
            found.append(&mut round.held);
            found.append(&mut rows.again);
            if time >= rows.send_at {
                found.append(&mut rows.unsent);
            }
        }
        let turn = if takes {
            let unreached = round.unreached.replace(PendingRows::default());
            unreached.map(|mut rows| {
                if goes_on {
                    // Without a record of what changed, classify the rows again.
                    found.extend(rows.ids());
                    return PendingRows::from(found);
                }
                rows.change(found);
                rows
            })
        } else {
            if let Some(unreached) = &mut round.unreached {
                for row in &found {
                    unreached.remove(row);
                }
            }
            Some(PendingRows::from(found))
        };
        if turn.as_ref().is_some_and(PendingRows::is_empty) {
            let outcome = settled.outcome;
            self.application.settled_rules.insert(key, settled);
            return Ok(Due::Nothing(outcome));
        }
        let turn = Turn {
            rows: turn,
            after: rows.after,
        };
        Ok(Due::Rows(turn, Some(Box::new(settled))))
    }

    /// Records that `rule` had no event to send at `cut`, or that its query
    /// passed a bound there. The query has no list whose rows take turns.
    pub(super) fn settle_rule(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        actor: PrincipalId,
        (cut, outcome): (Cut, Result<(), Failure>),
        projected: &Projection,
    ) -> HostResult<()> {
        if installed.branch.is_some() {
            return Ok(());
        }
        let Some((reads, personal)) = relations(&installed.plan, rule, projected) else {
            return Ok(());
        };
        let time = projected.policy.time as i64;
        let expiry = self.next_expiry(&installed.plan, &reads.relations, time)?;
        self.remember(
            (
                instance,
                rule,
                (personal || names_limits(&actor.0)).then_some(actor),
            ),
            Settled {
                outcome,
                plan: installed.hash,
                cut,
                relations: Some(reads.relations),
                time,
                expiry,
                rows: None,
            },
        );
        Ok(())
    }

    /// Records a turn of the list that `rule` takes row by row, before its events
    /// are sent.
    pub(super) fn settle_turn(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        (rule, list): (RuleId, RelationId),
        (writer, cause, actor): (&RuleWriter, Cause, PrincipalId),
        state: Option<Settled>,
        taken: Taken,
        projected: &Projection,
    ) -> HostResult<()> {
        if installed.branch.is_some() {
            return Ok(());
        }
        let plan = &installed.plan;
        let reads = relations(plan, rule, projected);
        // Without them, any commit can change the event of every row.
        let personal = reads.as_ref().is_none_or(|(_, personal)| *personal);
        let reads = reads.map(|(reads, _)| reads);
        let time = projected.policy.time as i64;
        let pause = taken.elapsed.as_millis() as u64 * u64::from(PAUSE);
        let mut settled = match state {
            Some(settled) => settled,
            None => Settled {
                outcome: Ok(()),
                plan: installed.hash,
                cut: taken.cut,
                relations: None,
                time,
                expiry: None,
                rows: None,
            },
        };
        settled.cut = taken.cut;
        let relations = reads.as_ref().map(|reads| reads.relations.clone());
        let linked = (reads.as_ref()).is_some_and(|reads| reads.referenced.contains(&list));
        if settled.relations.is_none()
            && let Some(relations) = &relations
        {
            settled.time = time;
            settled.expiry = self.next_expiry(plan, relations, time)?;
        }
        settled.relations = relations;
        let rows = settled.rows.get_or_insert_with(|| Rows {
            list,
            linked,
            after: Default::default(),
            rounds: BTreeMap::new(),
            again: BTreeSet::new(),
            unsent: BTreeSet::new(),
            send_at: 0,
            responses: Default::default(),
            requested: Default::default(),
            resume_at: 0,
        });
        rows.after = taken.left.after;
        rows.responses.0 = reads.map(|reads| reads.responses).unwrap_or_default();
        for row in taken.evaluated {
            rows.forget_responses(row);
        }
        for (response, asked) in taken.responses {
            for row in &asked {
                rows.requested.entry(*row).or_default().insert(response);
            }
            rows.responses.1.entry(response).or_default().extend(asked);
        }
        rows.again.extend(taken.again);
        if !taken.unsent.is_empty() {
            rows.unsent.extend(taken.unsent);
            rows.send_at = 0;
        }
        // A short turn for a few rows does not end the pause after a long one.
        rows.resume_at = rows.resume_at.max(self.issue_now() + pause);
        let round = (rows.rounds.entry(cause)).or_insert_with(|| Round::new(writer));
        if let (Some(unreached), Some(left)) = (&mut round.unreached, taken.left.rows) {
            unreached.merge(left);
        }
        let person = (personal || names_limits(&actor.0)).then_some(actor);
        self.remember((instance, rule, person), settled);
        Ok(())
    }

    /// Notes from which time on more requests of `rule` can be sent, or that the
    /// requests of the rows `asked` are all sent.
    pub(super) fn wait_for_rate(
        &mut self,
        (instance, rule, actor): ([u8; 32], RuleId, PrincipalId),
        asked: &BTreeSet<Id>,
        held: Option<u64>,
    ) {
        for person in readers(actor) {
            let settled = self
                .application
                .settled_rules
                .get_mut(&(instance, rule, person));
            if let Some(rows) = settled.and_then(|settled| settled.rows.as_mut()) {
                match held {
                    Some(at) => rows.send_at = at,
                    None => rows.unsent.retain(|row| !asked.contains(row)),
                }
            }
        }
    }

    /// Leaves the rows that `cause` still had to take to the next evaluation,
    /// because the cause ends and its person may not send the events.
    pub(super) fn abandon_turns(&mut self, instance: Option<[u8; 32]>, cause: Cause) {
        self.application.settled_rules.retain(|(id, ..), settled| {
            let Some(rows) = &mut settled.rows else {
                return true;
            };
            if instance.is_some_and(|instance| *id != instance) {
                return true;
            }
            let Some(round) = rows.rounds.remove(&cause) else {
                return true;
            };
            rows.again.extend(round.held);
            match round.unreached {
                Some(unreached) => {
                    rows.again.extend(unreached.ids());
                    true
                }
                // The next evaluation takes the whole list.
                None => false,
            }
        });
    }

    /// Keeps the rows of `listed` with an event over its allowance for `cause`.
    /// If the cause has any row left, returns where it goes on, and the time from
    /// which it may take the rows that had no turn yet.
    pub(super) fn end_turn(
        &mut self,
        instance: [u8; 32],
        rule: RuleId,
        (actor, cause): (PrincipalId, Cause),
        listed: Listed,
    ) -> Option<(After, Option<u64>)> {
        let rules = &mut self.application.settled_rules;
        for person in readers(actor) {
            let Some(settled) = rules.get_mut(&(instance, rule, person)) else {
                continue;
            };
            let Some(rows) = &mut settled.rows else {
                continue;
            };
            rows.again.extend(&listed.others);
            let Some(round) = rows.rounds.get_mut(&cause) else {
                continue;
            };
            let unreached = round.unreached.as_ref();
            let waits = unreached.is_none_or(|rows| !rows.is_empty()) || !round.held.is_empty();
            if !waits && listed.held.is_empty() {
                rows.rounds.remove(&cause);
                return None;
            }
            round.held.extend(listed.held);
            return Some((rows.after, waits.then_some(rows.resume_at)));
        }
        // The record was dropped after this turn.
        match listed.left {
            Some(after) => Some((after, Some(self.issue_now()))),
            None => (!listed.held.is_empty()).then(Default::default),
        }
    }

    /// The time in milliseconds by which rules take their turns.
    fn issue_now(&self) -> u64 {
        #[cfg(test)]
        if let Some(time) = self.application.issue_time {
            return time;
        }
        now()
    }

    /// The rows that `due` or a later evaluation takes, or `None` for every row.
    pub(super) fn owed_rows(
        &self,
        instance: [u8; 32],
        rule: RuleId,
        actor: PrincipalId,
        due: &Due,
    ) -> Option<BTreeSet<Id>> {
        let rules = &self.application.settled_rules;
        let (mut owed, settled) = match due {
            Due::Rows(turn, state) => (turn.rows.as_ref()?.ids().collect(), state.as_deref()),
            Due::Nothing(_) => {
                let mut found = readers(actor);
                let settled = found.find_map(|person| rules.get(&(instance, rule, person)));
                (BTreeSet::new(), settled)
            }
        };
        let rows = settled?.rows.as_ref()?;
        owed.extend(&rows.again);
        owed.extend(&rows.unsent);
        for round in rows.rounds.values() {
            owed.extend(round.unreached.as_ref()?.ids());
            owed.extend(&round.held);
        }
        Some(owed)
    }

    fn next_expiry(
        &self,
        plan: &ExecutablePlan,
        relations: &BTreeSet<RelationId>,
        time: i64,
    ) -> HostResult<Option<i64>> {
        Ok(self.reader.borrow_mut().read(|s| {
            let mut first: Option<i64> = None;
            for &relation in relations {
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
        })?)
    }

    fn remember(&mut self, key: RuleKey, settled: Settled) {
        let rules = &mut self.application.settled_rules;
        if rules.len() >= ENTRIES {
            rules.clear();
        }
        rules.insert(key, settled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limited_session_never_skips_rows_on_the_word_of_a_wider_session() {
        let person = PrincipalId([7; 32]);
        let session = crate::lifecycle::chain::direct(person, None, 0, [0; 32]).unwrap();
        let reader = session.capped_at_reader();
        let limited = reader.rule_reader().unwrap();
        assert_ne!(limited, person);
        assert!(readers(person).eq([None, Some(person)]));
        assert!(readers(limited).eq([Some(limited)]));
    }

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
            relations: Some(BTreeSet::new()),
            time: 100,
            expiry,
            rows: None,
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
