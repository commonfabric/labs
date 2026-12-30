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
                        OrderColumn::Field { field } => self
                            .aspects(Source::Field(relation, field), &[Slot, Membership, Order])?,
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
            RowResolve { relation, row } => {
                self.site.access = Some(Access::Point);
                self.observe(Slot, Value(row))?;
                self.aspects(Source::Relation(relation), &[Membership, Absence])
            }
            RowExists { row } => {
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
            Request {
                rule,
                ref arguments,
                owner,
            } => {
                let aspect = if plan.embedding_sink(rule).is_some() {
                    Payload
                } else {
                    Slot
                };
                self.values(aspect, arguments)?;
                if let Some(owner) = owner {
                    self.observe(Slot, Value(owner))?;
                }
                self.observe(Payload, Source::Query(plan.rules[&rule].query))?;
                self.aspects(
                    Source::Field(
                        RelationId(rule.0),
                        plan.response_field(rule).expect("request rule"),
                    ),
                    &[Slot, Payload, Absence],
                )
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
            Space { subject, .. } => self.values(Slot, subject.as_slice()),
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
                self.aspects(Value(array), &[Order, Count, Payload])?;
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
                self.aspects(Value(array), &[Order, Count, Payload])?;
                self.observe(Slot, Value(start))?;
                self.observe(Count, Value(delete))?;
                self.values(Payload, insert)
            }
            ArraySort {
                array,
                compare,
                ref captures,
            } => {
                self.aspects(Value(array), &[Order, Payload])?;
                self.observe(Order, Source::Function(compare))?;
                self.values(Order, captures)
            }
            ArrayReverse { array } => self.aspects(Value(array), &[Order, Payload]),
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
            } => self.values(Slot, &[map, key]),
            MapClear { map } | SetClear { set: map } => self.observe(Slot, Value(map)),
            SetAdd { set: array, value } | ArrayPush { array, value } => {
                self.observe(Slot, Value(array))?;
                self.observe(Payload, Value(value))
            }
            OptionalGet { value } => self.aspects(Value(value), &[Absence, Payload]),
            OptionalIsSome { value } | ReasonIs { value, .. } => {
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
            LabelMeets { value, requirement } => {
                self.observe(Control, Source::Grants)?;
                self.observe(Control, Source::Policy(requirement))?;
                self.observe(Payload, Value(value))
            }
            RequireIntegrity { value, meets } => {
                self.observe(Control, Value(meets))?;
                self.observe(Payload, Value(value))
            }
            // Only hits receive a rank.
            SearchRanks { keys, target, .. } => {
                self.values(Order, &[keys, target])?;
                self.values(Membership, &[keys, target])
            }
            RecordNew { ref fields } | RecordWith { ref fields, .. } => {
                if let RecordWith { record, .. } = op {
                    self.observe(Payload, Value(*record))?;
                }
                for field in fields {
                    self.observe(Payload, Value(field.value))?;
                }
                Ok(())
            }
            ArrayNew { ref elements }
            | SetNew {
                values: ref elements,
            } => self.values(Payload, elements),
            ArrayConcat { ref arrays } => {
                for &array in arrays {
                    self.aspects(Value(array), &[Order, Count, Payload])?;
                }
                Ok(())
            }
            MapNew { ref entries } => {
                for entry in entries {
                    self.observe(Slot, Value(entry.key))?;
                    self.observe(Payload, Value(entry.value))?;
                }
                Ok(())
            }
            LocalSet { local, value } => {
                self.observe(Slot, Source::Local(local))?;
                self.observe(Payload, Value(value))
            }
            LocalGet { local } => self.observe(Payload, Source::Local(local)),
            Context { .. } => self.observe(Payload, Source::Context),
            ReasonOf { input } => self.observe(Absence, Source::Parameter(input)),
            Constant { constant } => self.observe(Payload, Source::Constant(constant)),
            Copy { value }
            | OptionalSome { value }
            | RecordGet { record: value, .. }
            | UnionNew { value, .. }
            | UnionTag { value }
            | UnionGet { union: value, .. }
            | Not { value }
            | NumberNegate { value }
            | IntNegate { value }
            | DecimalNegate { value }
            | Convert { value, .. }
            | ContextNumber { value }
            | BlobType { value }
            | ToVector { numbers: value } => self.observe(Payload, Value(value)),
            BlobSize { value } => self.observe(Count, Value(value)),
            NumberArithmetic { left, right, .. }
            | IntArithmetic { left, right, .. }
            | DecimalArithmetic { left, right, .. }
            | NumberCompare { left, right, .. }
            | IntCompare { left, right, .. }
            | DecimalCompare { left, right, .. }
            | BoolEq { left, right }
            | EnumEq { left, right }
            | BlobEq { left, right }
            | Distance { left, right, .. } => self.values(Payload, &[left, right]),
            PrincipalOf { ref values, .. } => self.values(Payload, values),
            Library {
                op,
                ref arguments,
                regex,
            } => {
                if let Some(id) = regex {
                    self.observe(Payload, Source::Constant(id))?;
                }
                if matches!(op, LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS) {
                    self.observe(Membership, Source::Grants)?;
                }
                let aspect = match op.member_parts() {
                    Some((
                        LibraryOpId::MEMBER_UNAVAILABLE
                        | LibraryOpId::MEMBER_SYNCING
                        | LibraryOpId::VIEW_UNAVAILABLE,
                        ..,
                    )) => Absence,
                    _ if op == LibraryOpId::UNAVAILABLE => Absence,
                    _ => Payload,
                };
                self.values(aspect, arguments)
            }
            // Forwarding a slot to another block is not a read of its
            // contents. The child records its own direct uses.
            Block { .. } | Loop { .. } | OptionalNone | Null => Ok(()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use Aspect::*;
    use Source::Value;

    fn observed(op: Operation) -> Vec<(Aspect, Source)> {
        let mut site = Site::default();
        let mut budget = Budget(4096);
        let plan = crate::emit::new_plan(LineageId([0; 32]));
        Recorder {
            site: &mut site,
            budget: &mut budget,
        }
        .instruction(&op, &[], &plan)
        .unwrap();
        site.observations
            .into_iter()
            .map(|o| (o.aspect, o.source))
            .collect()
    }

    #[test]
    fn resolving_a_row_observes_the_target_relation() {
        let row = ValueId(3);
        let relation = RelationId(4);
        assert_eq!(
            observed(Operation::RowResolve { row, relation }),
            [
                (Slot, Value(row)),
                (Membership, Source::Relation(relation)),
                (Absence, Source::Relation(relation))
            ]
        );
    }

    #[test]
    fn record_updates_and_array_ranges_retain_the_original_payload() {
        let base = ValueId(1);
        let value = ValueId(2);
        let start = ValueId(3);
        let record = Operation::RecordWith {
            record: base,
            fields: vec![RecordEntry { field: 0, value }],
        };
        assert_eq!(
            observed(record),
            [(Payload, Value(base)), (Payload, Value(value))]
        );
        for op in [
            Operation::ArraySlice {
                array: base,
                start,
                end: None,
            },
            Operation::ArrayFill {
                array: base,
                start,
                end: None,
                value,
            },
        ] {
            let uses = observed(op);
            assert!(uses.contains(&(Payload, Value(base))));
            assert!(uses.contains(&(Slot, Value(start))));
        }
    }

    #[test]
    fn a_set_insertion_supplies_a_value_and_a_deletion_selects_it() {
        let set = ValueId(1);
        let value = ValueId(2);
        assert_eq!(
            observed(Operation::SetAdd { set, value }),
            [(Slot, Value(set)), (Payload, Value(value))]
        );
        assert_eq!(
            observed(Operation::SetDelete { set, value }),
            [(Slot, Value(set)), (Slot, Value(value))]
        );
    }
}
