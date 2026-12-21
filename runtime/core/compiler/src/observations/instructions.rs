//! Block-local slot identities and the inputs of each operation.
use super::*;

pub(super) fn visit<'a>(
    plan: &'a ExecutablePlan,
    applications: &mut Map<SubPlanUseId, Application>,
    limits: Limits,
    budget: &mut Budget,
) -> Result<Map<InstructionSite, Site>> {
    let mut sites = Map::new();
    for (i, function) in plan.functions.iter().enumerate() {
        let function_id = FunctionId(i as u32);
        let mut blocks = vec![(&function.body, Vec::new())];
        while let Some((block, path)) = blocks.pop() {
            budget.charge(
                "plan",
                4 * (block.parameters.len() + block.instructions.len()),
            )?;
            let mut slots = block.parameters.clone();
            for (j, instruction) in block.instructions.iter().enumerate() {
                budget.charge("plan", 112 + 4 * path.len())?;
                let key = InstructionSite {
                    function: function_id,
                    block_path: path.clone(),
                    instruction: j as u32,
                };
                let mut site = Site::default();
                if let Some(ty) = instruction.result {
                    site.result = Some(ValueId(slots.len() as u32));
                    slots.push(ty);
                }
                let mut nest = |tag, body: &'a Block| -> Result<()> {
                    if path.len() / 2 >= limits.max_nesting_depth.min(128) {
                        return Err(Diagnostic::error("plan", "D16", "block depth exceeded"));
                    }
                    budget.charge("plan", 40 + 4 * path.len())?;
                    let mut nested = path.clone();
                    nested.extend([j as u32, tag]);
                    blocks.push((body, nested));
                    Ok(())
                };
                match &instruction.operation {
                    Operation::Block { arm } => nest(0, &arm.body)?,
                    Operation::Loop { body, .. } => nest(0, body)?,
                    Operation::If { yes, no, .. } => {
                        nest(0, &yes.body)?;
                        nest(1, &no.body)?;
                    }
                    Operation::Switch { arms, default, .. } => {
                        for (&tag, arm) in arms {
                            nest(tag, &arm.body)?;
                        }
                        if let Some(arm) = default {
                            nest(u32::MAX, &arm.body)?;
                        }
                    }
                    _ => {}
                }
                if let Operation::InstanceCreate { sub_plan, bindings }
                | Operation::InstanceCreateRef {
                    sub_plan, bindings, ..
                } = &instruction.operation
                {
                    budget.charge("plan", bindings.len() * (96 + 4 * path.len()))?;
                    let app = applications
                        .get_mut(sub_plan)
                        .ok_or_else(|| invalid("missing application"))?;
                    app.bindings
                        .extend(bindings.iter().map(|(&input, &value)| Substitution {
                            input,
                            actual: Actual::Instruction(key.clone(), value),
                        }));
                }
                Recorder {
                    site: &mut site,
                    budget,
                }
                .instruction(&instruction.operation, &slots, plan)?;
                sites.insert(key, site);
            }
        }
    }
    Ok(sites)
}

impl Recorder<'_> {
    fn values(&mut self, aspect: Aspect, values: &[ValueId]) -> Result<()> {
        for &value in values {
            self.observe(aspect, Source::Value(value))?;
        }
        Ok(())
    }

    fn instruction(
        &mut self,
        op: &Operation,
        slots: &[TypeId],
        plan: &ExecutablePlan,
    ) -> Result<()> {
        use Aspect::*;
        use Operation::*;
        use Source::Value;

        match *op {
            RowScan { relation } => {
                self.site.access = Some(Access::Scan);
                self.aspects(Source::Relation(relation), &[Membership, Order, Slot])
            }
            RowSeek {
                relation,
                ref values,
                index,
                ..
            } => {
                self.site.access = Some(Access::Seek);
                self.values(Slot, values)?;
                self.observe(Slot, Source::Index(relation, index))?;
                self.aspects(Source::Relation(relation), &[Membership, Absence])?;
                let IndexDef::Ordered { keys } = &plan.relations[&relation].indexes[&index] else {
                    return Err(invalid("missing ordered index"));
                };
                for key in keys {
                    match key.column {
                        OrderColumn::Field { field } => {
                            self.aspects(Source::Field(relation, field), &[Slot, Membership])?
                        }
                        OrderColumn::InputOrder => {
                            self.observe(Order, Source::Relation(relation))?
                        }
                        OrderColumn::RowIdentity => {
                            self.observe(Slot, Source::Relation(relation))?
                        }
                    }
                }
                Ok(())
            }
            RowProbe {
                relation,
                row,
                field,
                ..
            } => {
                self.site.access = Some(Access::Point);
                self.observe(Slot, Value(row))?;
                self.observe(Membership, Source::Relation(relation))?;
                self.observe(Absence, Source::Field(relation, field))?;
                self.observe(Control, Source::Grants)
            }
            RowResolve { row, .. } | RowExists { row } => {
                self.site.access = Some(Access::Point);
                self.aspects(Value(row), &[Slot, Membership, Absence])
            }
            RowGet { row, field } => {
                // A query callback can receive the projected row itself.
                // Only a handle needs a lookup by identity.
                if matches!(
                    plan.types[slots[row.0 as usize].0 as usize],
                    TypeDef::Reference { .. }
                ) {
                    self.site.access = Some(Access::Point);
                    self.observe(Slot, Value(row))?;
                }
                self.observe(Payload, Source::RowField(row, field))
            }
            FieldGet { reference } => {
                self.site.access = Some(Access::Point);
                self.aspects(Value(reference), &[Slot, Payload])
            }
            CollectionPointRead {
                collection,
                reference,
            } => {
                self.site.access = Some(Access::Point);
                self.observe(Slot, Value(reference))?;
                self.aspects(Value(collection), &[Membership, Absence, Payload])
            }
            CollectionRead { collection } => {
                self.site.access = Some(Access::Scan);
                self.aspects(Value(collection), &[Membership, Order, Slot, Payload])
            }
            OutputRead {
                output,
                ref cardinality,
            }
            | QueryRef {
                reference: output,
                ref cardinality,
                ..
            } => {
                self.observe(Slot, Value(output))?;
                if let QueryRef { arguments, .. } = op {
                    self.values(Slot, arguments)?;
                }
                self.cardinality(Value(output), cardinality)
            }
            Query {
                query,
                ref arguments,
                ref cardinality,
            } => {
                self.values(Slot, arguments)?;
                self.cardinality(Source::Query(query), cardinality)
            }
            TextSearch {
                query,
                ref arguments,
            }
            | Nearest {
                query,
                ref arguments,
            } => {
                self.site.access = Some(Access::Seek);
                self.values(Slot, arguments)?;
                self.cardinality(Source::Query(query), &Cardinality::Many)
            }
            RowCreate {
                relation, record, ..
            } => {
                self.observe(Slot, Source::Relation(relation))?;
                self.observe(Payload, Value(record))
            }
            RowSet { row, value, .. }
            | FieldSet {
                reference: row,
                value,
            }
            | CollectionAppend {
                collection: row,
                value,
            }
            | SendMember {
                member: row,
                event: value,
                ..
            }
            | SendVerb {
                reference: row,
                event: value,
            } => {
                self.observe(Slot, Value(row))?;
                self.observe(Payload, Value(value))
            }
            RowRemove { row } => self.observe(Slot, Value(row)),
            RowMoveAfter { row, previous } => {
                self.observe(Slot, Value(row))?;
                self.observe(Order, Value(previous))
            }
            CollectionInsert {
                collection,
                value,
                before,
            } => {
                self.observe(Slot, Value(collection))?;
                self.observe(Order, Value(before))?;
                self.observe(Payload, Value(value))
            }
            CollectionMove {
                collection,
                occurrence,
                ..
            }
            | CollectionRemove {
                collection,
                occurrence,
            } => {
                self.values(Slot, &[collection, occurrence])?;
                if let CollectionMove {
                    before: Some(before),
                    ..
                } = op
                {
                    self.observe(Order, Value(*before))?;
                }
                Ok(())
            }
            InstanceCreate {
                sub_plan,
                ref bindings,
            }
            | InstanceCreateRef {
                sub_plan,
                ref bindings,
                ..
            } => {
                self.observe(Slot, Source::Application(sub_plan))?;
                if let InstanceCreateRef { reference, .. } = op {
                    self.observe(Slot, Value(*reference))?;
                }
                for &id in bindings.values() {
                    self.observe(Payload, Value(id))?;
                }
                Ok(())
            }
            PatternRef { sub_plan } => self.observe(Slot, Source::Application(sub_plan)),
            PatternBind {
                reference,
                ref bindings,
            } => {
                self.observe(Slot, Value(reference))?;
                for &id in bindings.values() {
                    self.observe(Payload, Value(id))?;
                }
                Ok(())
            }
            Enqueue { effect, request } => {
                self.observe(Slot, Source::Effect(effect))?;
                self.observe(Payload, Value(request))
            }
            Issue {
                event, key, owner, ..
            } => {
                self.observe(Slot, Value(key))?;
                if let Some(owner) = owner {
                    self.observe(Slot, Value(owner))?;
                }
                self.observe(Payload, Value(event))
            }
            Send { event, .. } | Embedding { text: event, .. } => {
                self.observe(Payload, Value(event))
            }
            ArrayLen { array } | MapSize { map: array } | SetSize { set: array } => {
                self.observe(Count, Value(array))
            }
            ArrayGet { array, index, .. } => {
                self.observe(Slot, Value(index))?;
                self.aspects(Value(array), &[Order, Absence, Payload])
            }
            ArraySet {
                array,
                index,
                value,
            }
            | MapSet {
                map: array,
                key: index,
                value,
            } => {
                self.values(Slot, &[array, index])?;
                self.observe(Payload, Value(value))
            }
            MapGet { map, key }
            | MapHas { map, key }
            | SetHas {
                set: map,
                value: key,
            } => {
                self.observe(Slot, Value(key))?;
                self.aspects(Value(map), &[Membership, Absence])?;
                if matches!(op, MapGet { .. }) {
                    self.observe(Payload, Value(map))?;
                }
                Ok(())
            }
            ArraySlice { array, start, end }
            | ArrayFill {
                array, start, end, ..
            } => {
                self.aspects(Value(array), &[Order, Count])?;
                self.observe(Slot, Value(start))?;
                if let Some(end) = end {
                    self.observe(Slot, Value(end))?;
                }
                if let ArrayFill { value, .. } = op {
                    self.observe(Payload, Value(*value))?;
                }
                Ok(())
            }
            ArraySplice {
                array,
                start,
                delete,
                ref insert,
            } => {
                self.aspects(Value(array), &[Order, Count])?;
                self.observe(Slot, Value(start))?;
                self.observe(Count, Value(delete))?;
                self.values(Payload, insert)
            }
            ArraySort {
                array,
                compare,
                ref captures,
            } => {
                self.observe(Order, Value(array))?;
                self.observe(Order, Source::Function(compare))?;
                self.values(Order, captures)
            }
            ArrayReverse { array } => self.observe(Order, Value(array)),
            ArrayPop { array } | ArrayShift { array } => {
                self.aspects(Value(array), &[Order, Absence, Payload])
            }
            MapEntries { map } | SetValues { set: map } => {
                self.aspects(Value(map), &[Membership, Order, Payload])
            }
            MapDelete { map, key }
            | SetDelete {
                set: map,
                value: key,
            }
            | SetAdd {
                set: map,
                value: key,
            } => self.values(Slot, &[map, key]),
            ArrayPush { array, value } => {
                self.observe(Slot, Value(array))?;
                self.observe(Payload, Value(value))
            }
            OptionalIsSome { value } | OptionalGet { value } | ReasonIs { value, .. } => {
                self.observe(Absence, Value(value))
            }
            RefEq { left, right } => self.values(Slot, &[left, right]),
            If { condition, .. }
            | Switch {
                value: condition, ..
            } => self.observe(Control, Value(condition)),
            Call {
                function,
                ref arguments,
            } => {
                self.observe(Payload, Source::Function(function))?;
                self.values(Payload, arguments)
            }
            MyRole { viewer, reference } => {
                self.observe(Control, Source::Grants)?;
                self.observe(Slot, Value(viewer))?;
                if let Some(reference) = reference {
                    self.observe(Slot, Value(reference))?;
                }
                Ok(())
            }
            LabelMeets { value, .. } => {
                self.observe(Control, Source::Grants)?;
                self.observe(Payload, Value(value))
            }
            SearchRanks { keys, target, .. } => self.values(Order, &[keys, target]),
            RecordNew { ref fields } | RecordWith { ref fields, .. } => {
                for field in fields {
                    self.observe(Payload, Value(field.value))?;
                }
                Ok(())
            }
            Copy { value } | RecordGet { record: value, .. } => self.observe(Payload, Value(value)),
            _ => Ok(()),
        }
    }

    fn cardinality(&mut self, source: Source, cardinality: &Cardinality) -> Result<()> {
        use Aspect::*;
        self.aspects(
            source,
            match cardinality {
                Cardinality::Many => &[Payload, Membership, Order, Count],
                Cardinality::OptionalRow => &[Payload, Membership, Absence],
            },
        )
    }
}
