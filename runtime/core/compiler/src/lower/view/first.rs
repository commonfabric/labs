//! Computes the properties that take public data only before the rest of a page
//! or a list row. A condition on private data makes what comes after it private
//! (LABEL-29 to 31), and such a property is refused then.

use super::shared::nested;
use super::*;
use commonfabric_core_ir::plan::{Changes, MAX_CHANGE_STEPS};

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
        let values: Vec<_> = computed.iter().map(|(field, v)| (*field, v.id)).collect();
        let may_move = columns.intersection(&public).copied().collect();
        let Movable {
            columns: mut first,
            early,
            changes,
            ..
        } = if self.ends(arm)?.is_empty() {
            self.movable(arm, &parts, &values, may_move, &[])?
        } else {
            Movable::default()
        };
        // The arm keeps what the first part does not need, and what that needs.
        let mut kept: Set<_> = (0..parts.uses.len())
            .filter(|index| !early.contains(index))
            .collect();
        let used = kept.iter().flat_map(|&index| &parts.uses[index]).copied();
        let late = computed.iter().filter(|(field, _)| !first.contains(field));
        kept.extend(parts.needed(used.chain(late.map(|(_, value)| value.id))));
        // What both parts need runs twice. A collection from before the condition
        // would then change twice. One that the arm makes is made twice also.
        let twice = |index| early.contains(index) && kept.contains(index);
        // What no value needs can still fail, and with it a rule or a handler
        // that reads the row. It stays in the arm, which computes a value.
        if first.len() == computed.len() || changes.iter().any(twice) {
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
        let mut front = arm.clone();
        for (frame, part, is_first) in [(&mut front, early, true), (arm, kept, false)] {
            let ids = arrange(&mut frame.block, part)?;
            let values = computed.iter_mut();
            let values = values.filter(|(field, _)| first.contains(field) == is_first);
            renumber(frame, &ids, values.map(|(_, value)| value));
        }
        Ok(Some((front, first)))
    }

    /// Whether an arm that shows no value of its own has a statement, or changes a
    /// collection from before the condition. Leaves out what nothing needs.
    pub(super) fn acts(&mut self, arm: &mut Frame) -> Result<bool> {
        let size = arm.block.instructions.len();
        self.graph.budget.charge(&arm.file, size)?;
        let slots = (0..arm.block.parameters.len() as u32).map(ValueId);
        compact_block(&self.plan.functions, &mut arm.block, slots)?;
        let ends = matches!(arm.block.exit, Exit::Fault { .. } | Exit::InvalidValue);
        if ends || arm.block.instructions.iter().any(|i| i.result.is_none()) {
            return Ok(true);
        }
        let parts = Parts::of(&mut arm.block)?;
        let found = self.collections(arm, &parts, &[])?;
        Ok(found.is_none_or(|(_, changed)| !changed.is_empty()))
    }

    /// The instructions that can end the function (VIEW-79).
    fn ends(&mut self, f: &Frame) -> Result<Vec<usize>> {
        let instructions = &f.block.instructions;
        let list = |ends: &dyn Fn(&Instruction) -> bool| {
            let all = instructions.iter().enumerate();
            all.filter(|(_, ins)| ends(ins)).map(|(at, _)| at).collect()
        };
        if instructions.iter().all(|ins| ins.result.is_some()) {
            return Ok(list(&|ins| ins.operation.may_leave_block()));
        }
        let writes = Writes::of(&self.plan.functions, &self.plan.types, &f.block);
        self.graph.budget.charge(&f.file, writes.steps() as usize)?;
        Ok(list(&|ins| writes.can_end(ins)))
    }

    /// Which of the `columns` can be computed before the rest of a block. `values`
    /// has every value that leaves the block, with its column.
    ///
    /// Nobody gets what stands after an instruction that can end the function, and
    /// what stands before it can show that it did not. So nothing moves unless
    /// these instructions, the `ends`, move too. Else only a collection can show
    /// the order. It shows a change, and a failure of what could have changed it.
    /// So the `ends` take what used their collections before a possible change with
    /// them. All columns that use a collection need whatever used it up to its last
    /// possible change, or they keep their places. A column that stays behind in an
    /// arm could otherwise lose a change that moves out of it.
    fn movable(
        &mut self,
        f: &Frame,
        parts: &Parts,
        values: &[(u32, ValueId)],
        mut columns: Set<u32>,
        ends: &[usize],
    ) -> Result<Movable> {
        let block = &f.block;
        let needs: Vec<_> = values
            .iter()
            .map(|&(field, id)| (field, id, parts.needed([id])))
            .collect();
        let size = needs.iter().map(|(.., part)| part.len()).sum();
        self.graph.budget.charge(&f.file, size)?;
        let Some((collections, from_before)) = self.collections(f, parts, &needs)? else {
            return Ok(Movable::default());
        };
        let first = before_ends(parts, &collections, ends);
        let placed = |part: &Set<usize>| part.iter().any(|&at| depends_on_place(block, at));
        if placed(&first) {
            return Ok(Movable::default());
        }
        for (field, _, part) in &needs {
            if placed(part) {
                columns.remove(field);
            }
        }
        for collection in &collections {
            let needed = collection.before_change(usize::MAX);
            let users = needs.iter().filter(|(field, _, part)| {
                collection.columns.contains(field)
                    || collection.used.iter().any(|at| part.contains(at))
            });
            let users: Vec<_> = users.collect();
            let moves = |part: &Set<usize>, at| part.contains(at) || first.contains(at);
            if !users
                .iter()
                .all(|(.., part)| needed.iter().all(|at| moves(part, at)))
            {
                users.iter().for_each(|(field, ..)| {
                    columns.remove(field);
                });
            }
        }
        let early = needs.iter().filter(|(field, ..)| columns.contains(field));
        Ok(Movable {
            early: early.flat_map(|(.., part)| part).copied().collect(),
            columns,
            ends: first,
            changes: from_before,
        })
    }

    /// The collections of a block that can change in it, and the instructions that
    /// can change one from before the block. Nothing if there is too much code to
    /// follow them. A view does not follow a failure further either, and then takes
    /// every collection for changed.
    fn collections(
        &mut self,
        f: &Frame,
        parts: &Parts,
        needs: &[(u32, ValueId, Set<usize>)],
    ) -> Result<Option<(Vec<Collection>, Vec<usize>)>> {
        let block = &f.block;
        let (functions, types) = (&self.plan.functions, &self.plan.types);
        let mut changes: Vec<_> = block
            .instructions
            .iter()
            .map(|_| Changes::new(functions, types))
            .collect();
        let results = block.instructions.iter().filter_map(|ins| ins.result);
        let kinds: Vec<_> = block.parameters.iter().copied().chain(results).collect();
        let locals: Vec<_> = block.instructions.iter().map(read_locals).collect();
        // Parameters and variables can hold one collection, so they are followed
        // together. A result that holds one from before it is found there.
        let parameters = block.parameters.len();
        let results = (parameters..kinds.len()).map(|id| (id..id + 1, false));
        let (mut collections, mut from_before) = (vec![], vec![]);
        for (from, before) in std::iter::once((0..parameters, true)).chain(results) {
            let mut holds = Changes::new(functions, types);
            let of_kind = kinds[..from.end].iter().enumerate();
            let mut held: Vec<_> = of_kind
                .map(|(id, ty)| from.contains(&id) && holds.holds(*ty))
                .collect();
            if !held.contains(&true) && !before {
                continue;
            }
            // The first instruction after the one that gives it.
            let maker = if before {
                None
            } else {
                parts.makers[from.start]
            };
            let start = maker.map_or(0, |at| at + 1);
            self.graph
                .budget
                .charge(&f.file, parts.uses.len() - start)?;
            let (mut used, mut changed) = (vec![], vec![]);
            for at in start..parts.uses.len() {
                let ins = &block.instructions[at];
                let mut uses = parts.uses[at].iter().any(|id| held[id.0 as usize]);
                let mut effect = changes[at].effect(&ins.operation, &held, None);
                for (local, ty) in locals[at].iter().filter(|_| before) {
                    if holds.holds(*ty) {
                        uses = true;
                        let other = changes[at].effect(&ins.operation, &held, Some(*local));
                        effect.changes |= other.changes;
                        effect.gives |= other.gives;
                    }
                }
                if uses {
                    used.push(at);
                }
                if effect.changes {
                    changed.push(at);
                }
                held.extend(
                    ins.result
                        .map(|ty| effect.gives && holds.passes(&ins.operation, ty)),
                );
            }
            if before {
                from_before.clone_from(&changed);
            }
            if !changed.is_empty() {
                let shown = needs.iter().filter(|(_, id, _)| held[id.0 as usize]);
                collections.push(Collection {
                    columns: shown.map(|(field, ..)| *field).collect(),
                    used,
                    changed,
                });
            }
        }
        let mut followed = true;
        for changes in &changes {
            let steps = changes.steps();
            self.graph.budget.charge(&f.file, steps as usize)?;
            followed &= steps <= MAX_CHANGE_STEPS;
        }
        Ok(followed.then_some((collections, from_before)))
    }

    /// Moves the instructions that can end the function to the front, since every
    /// value gets the label of what came before them. After them come those that
    /// `columns` of the returned record need. Each moves with everything it
    /// depends on, or it stays. The instructions keep their order otherwise.
    pub(super) fn compute_first(&mut self, f: &mut Frame, columns: &Set<u32>) -> Result<()> {
        self.graph
            .budget
            .charge(&f.file, f.block.instructions.len())?;
        let ends = self.ends(f)?;
        if columns.is_empty() && ends.is_empty() {
            return Ok(());
        }
        let parts = Parts::of(&mut f.block)?;
        let row = parts.row(&f.block).iter();
        let values: Vec<_> = row.map(|entry| (entry.field, entry.value)).collect();
        let first = self.movable(f, &parts, &values, columns.clone(), &ends)?;
        let block = &mut f.block;
        let mut order: Vec<_> = (0..block.instructions.len()).collect();
        order.sort_by_key(|index| (!first.ends.contains(index), !first.early.contains(index)));
        let ids = arrange(block, order)?;
        if let Exit::Return { value: Some(value) } = &mut block.exit {
            *value = ids[value];
        }
        Ok(())
    }
}

/// A collection that a block can change.
struct Collection {
    /// The columns that show the collection itself.
    columns: Vec<u32>,
    /// The instructions that use it, in their order.
    used: Vec<usize>,
    /// Those that can change it.
    changed: Vec<usize>,
}

impl Collection {
    /// What uses the collection up to its last possible change, of those that do
    /// not come after `at`.
    fn before_change(&self, at: usize) -> &[usize] {
        let last = self.changed.iter().rfind(|change| **change <= at);
        let count = last.map_or(0, |last| self.used.partition_point(|used| used <= last));
        &self.used[..count]
    }
}

/// The instructions that can end the function, with all that has to run before
/// them: what they need, and what used the same collection before a change.
fn before_ends(parts: &Parts, collections: &[Collection], ends: &[usize]) -> Set<usize> {
    let mut used_by: Map<usize, Vec<usize>> = Map::new();
    for (index, collection) in collections.iter().enumerate() {
        for &at in &collection.used {
            used_by.entry(at).or_default().push(index);
        }
    }
    let mut taken = vec![0; collections.len()];
    let mut found = Set::new();
    let mut next = ends.to_vec();
    while let Some(at) = next.pop() {
        if !found.insert(at) {
            continue;
        }
        let makers = parts.uses[at].iter();
        next.extend(makers.filter_map(|id| parts.makers[id.0 as usize]));
        for &index in used_by.get(&at).into_iter().flatten() {
            let before = collections[index].before_change(at);
            next.extend(before.iter().skip(taken[index]));
            taken[index] = taken[index].max(before.len());
        }
    }
    found
}

/// What can be computed before the rest of a block.
#[derive(Default)]
struct Movable {
    columns: Set<u32>,
    /// The instructions that the columns need.
    early: Set<usize>,
    /// The instructions that can end the function, and what runs before them.
    ends: Set<usize>,
    /// All instructions that could change a collection from before the block.
    changes: Vec<usize>,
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

/// The variables that an instruction reads, also in its own blocks, and their
/// types.
fn read_locals(ins: &Instruction) -> Map<LocalId, TypeId> {
    let inner = nested(&ins.operation);
    let inner = inner.into_iter().flat_map(|block| &block.instructions);
    std::iter::once(ins)
        .chain(inner)
        .filter_map(|ins| match ins.operation {
            Operation::LocalGet { local } => Some((local, ins.result?)),
            _ => None,
        })
        .collect()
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
