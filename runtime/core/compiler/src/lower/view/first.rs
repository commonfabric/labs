//! Computes the properties that take public data only before the rest of a page
//! or a list row. A condition on private data makes what comes after it private
//! (LABEL-29 to 31), and such a property is refused then.

use super::shared::nested;
use super::*;

impl Lower<'_, '_> {
    /// The columns that `compute_first` may move: every read in them, also in a
    /// condition around them, is public by its declaration. What comes after
    /// another one would get its label.
    pub(super) fn public_columns(&self, p: &mut Projection) -> Set<u32> {
        let mut columns = std::mem::take(&mut p.public_only);
        columns.retain(|&field| self.declared_public(&p.values[field as usize].1.trace));
        columns
    }

    /// Whether everyone may read each part of a value, by its declaration.
    pub(super) fn declared_public(&self, trace: &Trace) -> bool {
        trace.iter().all(|read| {
            let public = |id| flow::is_public(&self.plan.policies[&PolicyId(id)]);
            // A field of this pattern, which no pattern around it binds and
            // which leads to no other row or instance.
            let own = |id| {
                !self.bound.contains(&InputId(id))
                    && self.plan.inputs[&InputId(id)].wish.is_none()
                    && !self.holds_reference(self.plan.inputs[&InputId(id)].ty)
            };
            let place = read.place();
            (!read.dynamic || self.path_reads.contains(&place))
                && !self.reference_reads.contains(&place)
                && read.policy.is_none_or(public)
                && read.input.is_none_or(own)
        })
    }

    /// One instruction computes all that an arm of a condition shows. This gives
    /// the `columns` that get another one, so that what might be private does
    /// not keep them in its place.
    pub(super) fn split_columns(
        &self,
        columns: &Set<u32>,
        arm: &Frame,
        computed: &[&mut (FieldId, Value)],
    ) -> Set<u32> {
        let (public, other): (Vec<_>, Vec<_>) = computed
            .iter()
            .partition(|(_, value)| self.declared_public(&value.trace));
        if other.is_empty() || self.shows_order(&arm.block) {
            return Set::new();
        }
        let public = public.iter().map(|(field, _)| field.0);
        public.filter(|field| columns.contains(field)).collect()
    }

    /// Whether a block shows its order. An instruction that can leave the block,
    /// or that has no result, can end the function (VIEW-79), and then nobody
    /// gets what stands after it. A
    /// function can change a list that other instructions read, and nothing
    /// else in a view does (EFFECT-21).
    fn shows_order(&self, block: &Block) -> bool {
        let mut effects = ProjectionEffects::writes(&self.plan.functions);
        let mut changes = |ins: &Instruction| match &ins.operation {
            Operation::Call { function, .. }
            | Operation::ArraySort {
                compare: function, ..
            } => effects.call_has_effects(*function, Set::new()),
            _ => false,
        };
        block.instructions.iter().any(|ins| {
            let ends = ins.operation.may_leave_block()
                || ins.result.is_none() && !matches!(ins.operation, Operation::LocalSet { .. });
            let mut inner = nested(&ins.operation)
                .into_iter()
                .flat_map(|block| &block.instructions);
            ends || changes(ins) || inner.any(&mut changes)
        })
    }

    /// Moves the instructions that `columns` of the returned record need to
    /// `start`. A column moves with everything it depends on, or it stays. The
    /// instructions keep their order otherwise.
    pub(super) fn compute_first(
        &mut self,
        f: &mut Frame,
        start: usize,
        columns: &Set<u32>,
    ) -> Result<()> {
        self.graph
            .budget
            .charge(&f.file, f.block.instructions.len())?;
        if columns.is_empty() || self.shows_order(&f.block) {
            return Ok(());
        }
        let block = &mut f.block;
        let mut makers = vec![None; block.parameters.len()];
        let mut uses = vec![];
        let mut wanted = vec![];
        for (index, ins) in block.instructions.iter_mut().enumerate() {
            let mut used = vec![];
            operands(&mut ins.operation, |id| used.push(*id))?;
            uses.push(used);
            if ins.result.is_some() {
                makers.push(Some(index));
            }
            // The last record is the row of the page or of the list.
            if let Operation::RecordNew { fields } = &ins.operation {
                let entries = fields.iter().filter(|entry| columns.contains(&entry.field));
                wanted = entries.map(|entry| entry.value).collect();
            }
        }
        let mut early: Set<usize> = (0..start).collect();
        for id in wanted {
            let (mut part, mut next) = (Set::new(), vec![id]);
            while let Some(id) = next.pop() {
                if let Some(index) = makers[id.0 as usize]
                    && !early.contains(&index)
                    && part.insert(index)
                {
                    next.extend(&uses[index]);
                }
            }
            self.graph.budget.charge(&f.file, part.len())?;
            let stays = |&index: &usize| depends_on_place(&block.instructions[index].operation);
            if !part.iter().any(stays) {
                early.extend(part);
            }
        }
        reorder(block, &early)
    }
}

/// Whether an instruction uses a variable, or acts.
fn depends_on_place(op: &Operation) -> bool {
    use Operation::*;
    let placed = |op: &Operation| {
        matches!(
            op,
            LocalGet { .. } | LocalSet { .. } | Embedding { .. } | Issue { .. } | Request { .. }
        )
    };
    let mut inner = nested(op).into_iter().flat_map(|block| &block.instructions);
    placed(op) || inner.any(|ins| placed(&ins.operation))
}

/// Puts the instructions in `early` in front of the others, and gives each
/// result its new number.
fn reorder(block: &mut Block, early: &Set<usize>) -> Result<()> {
    let mut next = block.parameters.len() as u32;
    let mut order = vec![];
    for (index, ins) in block.instructions.drain(..).enumerate() {
        let id = ins.result.map(|_| ValueId(next));
        next += u32::from(id.is_some());
        order.push((!early.contains(&index), id, ins));
    }
    order.sort_by_key(|(later, ..)| *later);
    let mut ids: Map<_, _> = (0..block.parameters.len() as u32)
        .map(|id| (ValueId(id), ValueId(id)))
        .collect();
    for (_, id, mut ins) in order {
        operands(&mut ins.operation, |id| *id = ids[id])?;
        if let Some(id) = id {
            ids.insert(id, ValueId(ids.len() as u32));
        }
        block.instructions.push(ins);
    }
    if let Exit::Return { value: Some(value) } = &mut block.exit {
        *value = ids[value];
    }
    Ok(())
}
