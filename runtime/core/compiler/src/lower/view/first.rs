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

    /// One instruction computes all that an arm of a condition has to, so what
    /// might be private would keep the `columns` in their place. Takes what the
    /// columns need out of the arm. Gives a frame that computes it and nothing
    /// else, and the columns in it. Those that stay leave `columns`.
    pub(super) fn split_arm(
        &mut self,
        columns: &mut Set<u32>,
        arm: &mut Frame,
        computed: &mut [(&mut (FieldId, Value), ConstantId)],
    ) -> Result<Option<(Frame, Set<u32>)>> {
        let mut computed: Vec<_> = computed
            .iter_mut()
            .map(|((field, value), _)| (field.0, value))
            .collect();
        if !computed.iter().any(|(field, _)| columns.contains(field)) {
            return Ok(None);
        }
        let size = arm.block.instructions.len();
        self.graph.budget.charge(&arm.file, size)?;
        // Until now each nested block takes every value. The arm keeps its own
        // parameters, which the condition gives it by their place.
        let slots = (0..arm.block.parameters.len() as u32).map(ValueId);
        let used: Vec<_> = slots
            .chain(computed.iter().map(|(_, value)| value.id))
            .collect();
        let ids = compact_block(&self.plan.functions, &mut arm.block, used)?;
        renumber(arm, &ids, computed.iter_mut().map(|(_, value)| value));

        let public: Set<_> = computed
            .iter()
            .filter(|(_, value)| self.declared_public(&value.trace))
            .map(|(field, _)| *field)
            .collect();
        let parts = Parts::of(&mut arm.block)?;
        let all = parts.needed(computed.iter().map(|(_, value)| value.id));
        if public.len() == computed.len() && all.len() == parts.uses.len() {
            return Ok(None);
        }
        let (mut first, mut early) = (Set::new(), Set::new());
        let values = computed.iter().map(|(_, value)| value.id);
        if !shows_order(&self.plan.functions, &mut arm.block, values)? {
            for (field, value) in &computed {
                if columns.contains(field) && public.contains(field) {
                    let part = parts.needed([value.id]);
                    self.graph.budget.charge(&arm.file, part.len())?;
                    if !part
                        .iter()
                        .any(|&index| depends_on_place(&arm.block, index))
                    {
                        early.extend(part);
                        first.insert(*field);
                    }
                }
            }
        }
        // What no value needs can still fail, and with it a rule or a handler
        // that reads the row. It stays in the arm, which computes a value.
        if first.len() == computed.len() {
            first.clear();
        }
        // What stays with a private value cannot move out of the condition.
        for (field, _) in &computed {
            if !first.contains(field) {
                columns.remove(field);
            }
        }
        if first.is_empty() {
            return Ok(None);
        }
        // The arm keeps what the first part does not need, and what that needs.
        let mut kept: Set<_> = (0..parts.uses.len())
            .filter(|index| !early.contains(index))
            .collect();
        let used = kept.iter().flat_map(|&index| &parts.uses[index]).copied();
        let late = computed.iter().filter(|(field, _)| !first.contains(field));
        kept.extend(parts.needed(used.chain(late.map(|(_, value)| value.id))));
        let mut front = arm.clone();
        for (frame, part, is_first) in [(&mut front, early, true), (arm, kept, false)] {
            let ids = arrange(&mut frame.block, part)?;
            let values = computed.iter_mut();
            let values = values.filter(|(field, _)| first.contains(field) == is_first);
            renumber(frame, &ids, values.map(|(_, value)| value));
        }
        Ok(Some((front, first)))
    }

    /// Moves the instructions that `columns` of the returned record need to the
    /// front. A column moves with everything it depends on, or it stays. The
    /// instructions keep their order otherwise.
    pub(super) fn compute_first(&mut self, f: &mut Frame, columns: &Set<u32>) -> Result<()> {
        self.graph
            .budget
            .charge(&f.file, f.block.instructions.len())?;
        let block = &mut f.block;
        let returned = match block.exit {
            Exit::Return { value } => value,
            _ => None,
        };
        if columns.is_empty() || shows_order(&self.plan.functions, block, returned)? {
            return Ok(());
        }
        let parts = Parts::of(block)?;
        let mut early = Set::new();
        for entry in parts.row(block) {
            if columns.contains(&entry.field) {
                let part = parts.needed([entry.value]);
                self.graph.budget.charge(&f.file, part.len())?;
                let moves = |index: &&usize| !early.contains(*index);
                if !part
                    .iter()
                    .filter(moves)
                    .any(|&index| depends_on_place(block, index))
                {
                    early.extend(part);
                }
            }
        }
        let mut order: Vec<_> = (0..block.instructions.len()).collect();
        order.sort_by_key(|index| !early.contains(index));
        let ids = arrange(block, order)?;
        if let Exit::Return { value: Some(value) } = &mut block.exit {
            *value = ids[value];
        }
        Ok(())
    }
}

/// The parameters that these columns of the returned row need.
pub(super) fn parameters_of(block: &mut Block, columns: &Set<u32>) -> Result<Set<ValueId>> {
    let parts = Parts::of(block)?;
    let row = parts.row(block).iter();
    let values: Vec<_> = row
        .filter(|entry| columns.contains(&entry.field))
        .map(|entry| entry.value)
        .collect();
    let needed = parts.needed(values.iter().copied());
    let used = needed.iter().flat_map(|&index| &parts.uses[index]);
    let used = used.copied().chain(values);
    Ok(used
        .filter(|id| parts.makers[id.0 as usize].is_none())
        .collect())
}

/// Whether a block shows its order. An instruction that has no result can end
/// the function (VIEW-79), and then nobody gets what stands after it. So can one
/// that leaves the block, which the compiler does not make in a view. An
/// instruction can also change a collection that others read: a view can call a
/// function that changes a list, and it can change a `Map` or a `Set` itself.
/// One that only fills a new collection for its own result, such as
/// `new Set(names)`, shows nothing. `values` are those that leave the block.
/// They count as uses, since one of them can be a collection that another
/// instruction fills.
fn shows_order(
    functions: &[Function],
    block: &mut Block,
    values: impl IntoIterator<Item = ValueId>,
) -> Result<bool> {
    let mut uses = Map::<_, usize>::new();
    for id in values {
        *uses.entry(id).or_default() += 1;
    }
    for ins in &mut block.instructions {
        let mut used = Set::new();
        operands(&mut ins.operation, |id| {
            used.insert(*id);
        })?;
        for id in used {
            *uses.entry(id).or_default() += 1;
        }
    }
    let mut effects = ProjectionEffects::writes(functions);
    let mut own = Set::new();
    let mut next = block.parameters.len() as u32;
    for ins in &block.instructions {
        if ins.operation.may_leave_block()
            || ins.result.is_none() && !matches!(ins.operation, Operation::LocalSet { .. })
        {
            return Ok(true);
        }
        let std::ops::ControlFlow::Continue(new) =
            effects.operation(&ins.operation, &|id| own.contains(id))
        else {
            return Ok(true);
        };
        if ins.result.is_some() {
            let id = ValueId(next);
            if new && uses.get(&id) == Some(&1) {
                own.insert(id);
            }
            next += 1;
        }
    }
    Ok(false)
}

/// What the instructions of a block use and give.
struct Parts {
    /// The instruction that gives a value. A parameter has none.
    makers: Vec<Option<usize>>,
    uses: Vec<Vec<ValueId>>,
}

impl Parts {
    fn of(block: &mut Block) -> Result<Self> {
        let mut makers = vec![None; block.parameters.len()];
        let mut uses = vec![];
        for (index, ins) in block.instructions.iter_mut().enumerate() {
            let mut used = vec![];
            operands(&mut ins.operation, |id| used.push(*id))?;
            uses.push(used);
            makers.extend(ins.result.map(|_| Some(index)));
        }
        Ok(Self { makers, uses })
    }

    /// The fields of the row that a function returns, or that a page returns as
    /// the only one of its list.
    fn row<'b>(&self, block: &'b Block) -> &'b [RecordEntry] {
        let Exit::Return {
            value: Some(mut id),
        } = block.exit
        else {
            return &[];
        };
        while let Some(index) = self.makers[id.0 as usize] {
            match &block.instructions[index].operation {
                Operation::RecordNew { fields } => return fields,
                Operation::ArrayNew { elements } if elements.len() == 1 => id = elements[0],
                _ => break,
            }
        }
        &[]
    }

    /// The instructions that compute the values.
    fn needed(&self, ids: impl IntoIterator<Item = ValueId>) -> Set<usize> {
        let mut found = Set::new();
        let mut next: Vec<_> = ids.into_iter().collect();
        while let Some(id) = next.pop() {
            if let Some(index) = self.makers[id.0 as usize]
                && found.insert(index)
            {
                next.extend(&self.uses[index]);
            }
        }
        found
    }
}

/// Whether an instruction uses a variable, or acts.
fn depends_on_place(block: &Block, index: usize) -> bool {
    use Operation::*;
    let placed = |op: &Operation| {
        matches!(
            op,
            LocalGet { .. } | LocalSet { .. } | Embedding { .. } | Issue { .. } | Request { .. }
        )
    };
    let op = &block.instructions[index].operation;
    let mut inner = nested(op).into_iter().flat_map(|block| &block.instructions);
    placed(op) || inner.any(|ins| placed(&ins.operation))
}

/// Leaves the instructions at these places, in this order, and gives each
/// result its new number. Gives the old and the new numbers.
fn arrange(
    block: &mut Block,
    order: impl IntoIterator<Item = usize>,
) -> Result<Map<ValueId, ValueId>> {
    let mut next = block.parameters.len() as u32;
    let mut old = vec![];
    for ins in block.instructions.drain(..) {
        let id = ins.result.map(|_| ValueId(next));
        next += u32::from(id.is_some());
        old.push(Some((id, ins)));
    }
    let mut ids: Map<_, _> = (0..block.parameters.len() as u32)
        .map(|id| (ValueId(id), ValueId(id)))
        .collect();
    for index in order {
        let Some((id, mut ins)) = old[index].take() else {
            continue;
        };
        operands(&mut ins.operation, |id| *id = ids[id])?;
        if let Some(id) = id {
            ids.insert(id, ValueId(ids.len() as u32));
        }
        block.instructions.push(ins);
    }
    Ok(ids)
}

/// Gives the slots of a frame and some of its values their new numbers.
fn renumber<'a, 'b: 'a>(
    frame: &mut Frame,
    ids: &Map<ValueId, ValueId>,
    values: impl Iterator<Item = &'a mut &'b mut Value>,
) {
    let mut slots: Vec<_> = ids.iter().map(|(old, new)| (new.0, *old)).collect();
    slots.sort_unstable();
    let types = slots.iter().map(|(_, old)| frame.types[old.0 as usize]);
    frame.types = types.collect();
    for value in values {
        value.id = ids[&value.id];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block makes a set, and a second instruction fills it. The order shows
    /// if the set itself leaves the block, and not if the filled one does.
    #[test]
    fn a_collection_that_leaves_the_block_before_it_is_filled_shows_the_order() {
        let ty = TypeId(0);
        let add = Instruction {
            result: Some(ty),
            operation: Operation::SetAdd {
                set: ValueId(0),
                value: ValueId(1),
            },
        };
        let fill = Arm {
            arguments: vec![ValueId(1), ValueId(0)],
            body: Block {
                parameters: vec![ty; 2],
                result: Some(ty),
                instructions: vec![add],
                exit: Exit::Yield {
                    value: Some(ValueId(2)),
                },
            },
        };
        let operations = [
            Operation::SetNew { values: vec![] },
            Operation::Block {
                arm: Box::new(fill),
            },
        ];
        let mut block = Block {
            parameters: vec![ty],
            result: None,
            instructions: operations
                .map(|operation| Instruction {
                    result: Some(ty),
                    operation,
                })
                .into(),
            exit: Exit::Yield { value: None },
        };
        let mut shown = |id| shows_order(&[], &mut block, [ValueId(id)]).unwrap();
        assert!(shown(1));
        assert!(!shown(2));
    }
}
