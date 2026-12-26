//! Finds the elements for public data that keep their place after a private
//! value. Everything that a run computes after it branched on that value has its
//! label (LABEL-29 to 31), so the server refuses the element.

use super::*;
use commonfabric_core_ir::plan::{MAX_CALLS, MAX_CHANGE_STEPS, RecordEntry};

/// The reads in the label of a value. The parts of a record or of a new list
/// have labels of their own.
#[derive(Clone, Default)]
struct Label {
    reads: Trace,
    parts: Map<u32, Rc<Label>>,
}

impl Label {
    fn all(&self) -> Trace {
        let parts = self.parts.values().flat_map(|part| part.all());
        self.reads.iter().cloned().chain(parts).collect()
    }
}

impl Lower<'_, '_> {
    /// Keeps the elements whose condition or property `public_columns` does not
    /// move, with the reads that a run branches on before it. Only the whole
    /// pattern says which of them are private.
    pub(super) fn record_late(
        &mut self,
        f: &Frame,
        p: &mut Projection,
        moved: &Set<u32>,
    ) -> Result<()> {
        let placed = std::mem::take(&mut p.placed);
        let kept: Vec<_> = p
            .public
            .iter()
            .chain(&placed)
            .filter(|(field, ..)| !moved.contains(&field.0))
            .cloned()
            .collect();
        if kept.is_empty() {
            return Ok(());
        }
        let mut values = vec![Rc::default(); f.block.parameters.len()];
        for (name, value) in &f.slots {
            if let (Some(slot), Some(label)) =
                (self.state.get(name), values.get_mut(value.id.0 as usize))
            {
                let relation = &self.plan.relations[&slot.relation];
                let policy = match slot.field {
                    Some(field) => relation.fields[&field].floor,
                    None => relation.policies.existence,
                };
                let mut read = self.influence(f, name, Span::new(0, 0), policy, false);
                Rc::make_mut(&mut read).input = Some(slot.input.0);
                *label = Rc::new(Label {
                    reads: [read].into(),
                    ..Label::default()
                });
            }
        }
        let mut run = Run {
            lower: self,
            frame: f,
            branch: Trace::new(),
            locals: Map::new(),
            calls: vec![],
            loops: 0,
            steps: 0,
        };
        let done = run.block(&f.block, &mut values);
        let steps = run.steps;
        self.graph.budget.charge(&f.file, steps as usize)?;
        if done.is_none() {
            return Ok(());
        }
        for (field, name, at) in kept {
            let value = &p.values[field.0 as usize].1;
            let own = self.carried(&f.file, &value.trace)?;
            let Some(label) = values.get(value.id.0 as usize) else {
                continue;
            };
            // A read of a slot has no place here. The columns show where it is.
            let before = label.reads.iter().map(|read| {
                let same = |other: &&Rc<flow::Influence>| {
                    (&other.read, other.policy, other.input)
                        == (&read.read, read.policy, read.input)
                };
                let columns = p.values.iter().map(|(_, value)| value);
                let decides =
                    |value: &&Value| matches!(self.plan.types[value.ty.0 as usize], TypeDef::Bool);
                let found = columns
                    .clone()
                    .filter(decides)
                    .chain(columns)
                    .find_map(|value| value.trace.iter().find(same));
                found.unwrap_or(read).clone()
            });
            self.late.push(flow::Late {
                name,
                at,
                value: own,
                before: before.collect(),
            });
        }
        Ok(())
    }
}

/// Follows the labels of one run from the plan alone, as the evaluator does.
/// What it does not follow has no label here, so it finds too few reads and
/// never one too many.
struct Run<'r, 'a, 'b> {
    lower: &'r Lower<'a, 'b>,
    frame: &'r Frame,
    branch: Trace,
    locals: Map<LocalId, Rc<Label>>,
    calls: Vec<FunctionId>,
    loops: u32,
    steps: u64,
}

impl Run<'_, '_, '_> {
    /// Adds the label of each result to `values`. Gives the label of what the
    /// block gives, or nothing if there is too much code.
    fn block(&mut self, block: &Block, values: &mut Vec<Rc<Label>>) -> Option<Rc<Label>> {
        let mut types = block.parameters.clone();
        self.steps += types.len() as u64;
        for ins in &block.instructions {
            let label = self.operation(&ins.operation, values, &types)?;
            if let Some(ty) = ins.result {
                types.push(ty);
                values.push(self.after_branch(label));
            }
        }
        let given = match &block.exit {
            Exit::Return { value } | Exit::Yield { value } => *value,
            Exit::Branch { target } if target.depth == 0 => target.arguments.first().copied(),
            Exit::BranchIf { condition, .. } => {
                self.branch_on(&at(values, *condition).reads);
                None
            }
            _ => None,
        };
        Some(given.map_or_else(Rc::default, |id| at(values, id)))
    }

    /// The read of a stored field. Another row has no declaration here.
    fn field(&self, row: Option<&TypeId>, field: FieldId) -> Option<Rc<flow::Influence>> {
        let relation = self.lower.relation(*row?).ok()?;
        let policy = self.lower.plan.relations[&relation]
            .fields
            .get(&field)?
            .floor;
        let names = &self.lower.lock.fields.get(&relation.0)?.active;
        let (name, _) = names.iter().find(|(_, id)| **id == field.0)?;
        let span = Span::new(0, 0);
        Some(self.lower.influence(self.frame, name, span, policy, false))
    }

    fn after_branch(&mut self, label: Rc<Label>) -> Rc<Label> {
        if self.branch.is_subset(&label.reads) {
            return label;
        }
        let mut label = Rc::unwrap_or_clone(label);
        label.reads.extend(self.branch.iter().cloned());
        Rc::new(label)
    }

    fn branch_on(&mut self, reads: &Trace) {
        self.branch.extend(reads.iter().cloned());
    }

    fn arm(&mut self, arm: &Arm, values: &[Rc<Label>]) -> Option<Rc<Label>> {
        self.steps += arm.arguments.len() as u64;
        let mut inner = arm.arguments.iter().map(|&id| at(values, id)).collect();
        self.block(&arm.body, &mut inner)
    }

    /// Runs each arm from the same branch label, and joins what they give.
    fn arms<'x>(
        &mut self,
        arms: impl Iterator<Item = &'x Arm>,
        values: &[Rc<Label>],
    ) -> Option<Rc<Label>> {
        let before = self.branch.clone();
        let (mut after, mut given) = (before.clone(), Label::default());
        for arm in arms {
            self.branch.clone_from(&before);
            let label = self.arm(arm, values)?;
            after.append(&mut self.branch);
            join(&mut given, &label);
        }
        self.branch = after;
        Some(Rc::new(given))
    }

    fn operation(
        &mut self,
        operation: &Operation,
        values: &[Rc<Label>],
        types: &[TypeId],
    ) -> Option<Rc<Label>> {
        use Operation::*;
        self.steps += 1 + self.branch.len() as u64;
        if self.steps > MAX_CHANGE_STEPS {
            return None;
        }
        let reads = |id: &ValueId| at(values, *id).reads.clone();
        let of = |reads: Trace| {
            Some(Rc::new(Label {
                reads,
                parts: Map::new(),
            }))
        };
        let both = |a: &ValueId, b: &ValueId| &reads(a) | &reads(b);
        match operation {
            RecordNew { fields } => Some(Rc::new(Label {
                reads: Trace::new(),
                parts: parts(fields, values),
            })),
            ArrayNew { elements } => Some(Rc::new(Label {
                reads: Trace::new(),
                parts: (0..)
                    .zip(elements.iter().map(|&id| at(values, id)))
                    .collect(),
            })),
            RecordGet { record, field } => {
                let record = at(values, *record);
                let mut label = record.parts.get(field).cloned().unwrap_or_default();
                Rc::make_mut(&mut label)
                    .reads
                    .extend(record.reads.iter().cloned());
                Some(label)
            }
            // A loop reads each element in turn.
            ArrayGet { array, index, .. } => {
                let array = at(values, *array);
                let mut found = &array.reads | &reads(index);
                if self.loops > 0 {
                    found.append(&mut array.all());
                }
                of(found)
            }
            RowGet { row, field } => {
                let mut reads = reads(row);
                reads.extend(self.field(types.get(row.0 as usize), *field));
                of(reads)
            }
            Copy { value } | OptionalSome { value } => Some(at(values, *value)),
            Not { value } | NumberNegate { value } | FieldGet { reference: value } => {
                of(reads(value))
            }
            RowResolve { row, .. } => of(reads(row)),
            BoolEq { left, right } | EnumEq { left, right } => of(both(left, right)),
            NumberCompare { left, right, .. } | IntCompare { left, right, .. } => {
                let reads = both(left, right);
                self.branch_on(&reads);
                of(reads)
            }
            OptionalIsSome { value } | OptionalGet { value } | Convert { value, .. } => {
                let label = at(values, *value);
                self.branch_on(&label.reads);
                Some(label)
            }
            Library { arguments, .. } => {
                let all = arguments.iter().flat_map(|&id| at(values, id).all());
                let reads: Trace = all.collect();
                self.branch_on(&reads);
                of(reads)
            }
            LocalGet { local } => Some(self.locals.get(local).cloned().unwrap_or_default()),
            LocalSet { local, value } => {
                let label = self.after_branch(at(values, *value));
                self.locals.insert(*local, label);
                Some(Rc::default())
            }
            Block { arm } => self.arm(arm, values),
            If { condition, yes, no } => {
                self.branch_on(&reads(condition));
                self.arms([&**yes, &**no].into_iter(), values)
            }
            Switch {
                value,
                arms,
                default,
            } => {
                self.branch_on(&reads(value));
                self.arms(arms.values().chain(default.as_deref()), values)
            }
            Loop { initial, body } => {
                self.steps += initial.len() as u64;
                let mut inner = initial.iter().map(|&id| at(values, id)).collect();
                self.loops += 1;
                self.block(body, &mut inner)?;
                self.loops -= 1;
                // What ends the loop gives its result from inside.
                Some(Rc::default())
            }
            Call {
                function,
                arguments,
            } => {
                let Some(callee) = self.lower.plan.functions.get(function.0 as usize) else {
                    return Some(Rc::default());
                };
                if self.calls.len() >= MAX_CALLS || self.calls.contains(function) {
                    return Some(Rc::default());
                }
                let mut inner = arguments.iter().map(|&id| at(values, id)).collect();
                let locals = std::mem::take(&mut self.locals);
                self.calls.push(*function);
                let given = self.block(&callee.body, &mut inner)?;
                self.calls.pop();
                self.locals = locals;
                let mut given = Rc::unwrap_or_clone(given);
                for argument in arguments {
                    given.reads.append(&mut reads(argument));
                }
                Some(Rc::new(given))
            }
            _ => Some(Rc::default()),
        }
    }
}

fn at(values: &[Rc<Label>], id: ValueId) -> Rc<Label> {
    values.get(id.0 as usize).cloned().unwrap_or_default()
}

fn parts(fields: &[RecordEntry], values: &[Rc<Label>]) -> Map<u32, Rc<Label>> {
    let entry = |entry: &RecordEntry| (entry.field, at(values, entry.value));
    fields.iter().map(entry).collect()
}

fn join(into: &mut Label, other: &Label) {
    into.reads.extend(other.reads.iter().cloned());
    for (field, part) in &other.parts {
        join(Rc::make_mut(into.parts.entry(*field).or_default()), part);
    }
}
