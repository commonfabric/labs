//! Isolates unreadable inputs before a display projection runs.
//! Reading them in the function would put their labels on its fuel observation
//! and refuse even the independent children of a link.

use super::*;

impl Evaluator<'_> {
    /// Only the display path may omit a destination. Ordinary reads, queries
    /// called by handlers and queries selecting rows retain their full checks.
    pub fn read_display(
        &self,
        view: ViewId,
        display: &Clearance,
        args: &[Datum],
        labels: &mut LabelDictionary,
        budget: u64,
        counts: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        let query = self.plan.views.get(&view).ok_or(Refusal::Missing)?.query;
        let editors = self.editor_display(view, &self.plan.queries[&query], display, labels)?;
        evaluate(
            &Evaluator {
                world: editors.as_ref().unwrap_or(self.world),
                slice_view: Some(query),
                ..self.as_view()
            },
            (query, args, Some((view, display))),
            labels.observed_public(),
            labels,
            budget,
            counts,
            None,
        )
    }

    /// A shared editor receives its text through the checked stream. A
    /// conditional editor can dereference the field inside an arm of the
    /// projection. Give that arm an empty baseline only when the text cannot
    /// affect any other column, the row count, or the choice of arm on screen.
    fn editor_display(
        &self,
        view: ViewId,
        query: &QueryDef,
        display: &Clearance,
        labels: &mut LabelDictionary,
    ) -> Result<Option<crate::runtime::World>, Refusal> {
        let [node] = query.nodes.as_slice() else {
            return Ok(None);
        };
        let Operator::ApplyWithArguments {
            arguments,
            sources,
            function,
            ..
        } = &node.operator
        else {
            return Ok(None);
        };
        if !sources.is_empty() {
            return Ok(None);
        }
        let mut editors = std::collections::BTreeSet::new();
        let mut bindings = std::collections::BTreeSet::new();
        for (id, hole, input) in self.plan.shared_editors() {
            let template = &self.plan.templates[&id];
            if template.view == view
                && let Some(binding) = self.world.inputs.get(&input)
            {
                editors.insert(template.holes[&hole].field.0);
                bindings.insert(binding);
            }
        }
        if editors.is_empty() {
            return Ok(None);
        }
        let mut denied = BTreeMap::new();
        for p in &query.parameters {
            let ParameterSource::Input { input } = p.source else {
                continue;
            };
            let Some((key, field)) = self
                .world
                .inputs
                .get(&input)
                .filter(|b| bindings.contains(*b))
            else {
                continue;
            };
            let Some(value) = self
                .world
                .rows
                .get(key)
                .and_then(|row| row.fields.get(field))
            else {
                continue;
            };
            if matches!(*value.value, Value::Text(_))
                && (!cfc::readable(value, self.session.clearance(), labels)
                    .map_err(|_| Refusal::Refused)?
                    || !cfc::readable(value, display, labels).map_err(|_| Refusal::Refused)?)
            {
                denied.insert(p.id, (key, field));
            }
        }
        if denied.is_empty() {
            return Ok(None);
        }
        let mut hidden = Vec::with_capacity(arguments.len());
        for arg in arguments {
            hidden.push(match arg {
                QueryArgument::Parameter { id } => denied.contains_key(id),
                QueryArgument::Constant { .. } => false,
                _ => return Ok(None),
            });
        }
        let body = &self.plan.functions[function.0 as usize].body;
        let Ok(fields) = masked_fields(body, hidden, true) else {
            return Ok(None);
        };
        if fields.is_empty() || fields.iter().any(|id| !editors.contains(id)) {
            return Ok(None);
        }
        let mut world = self.world.clone();
        for (key, field) in denied.into_values() {
            let row = world.rows.get_mut(key).ok_or(Refusal::Missing)?;
            row.fields
                .insert(*field, Datum::new(Value::Text("".into()), labels.public()));
        }
        Ok(Some(world))
    }
}

#[derive(Default)]
pub(super) struct Mask {
    pub reads: Option<Rc<crate::runtime::DisplayReads>>,
    pub scans: Vec<usize>,
    pub fields: Vec<u32>,
}

impl Read<'_, '_> {
    // Omit a scan or replace a parameter only if
    // all its uses end at display destinations in one fixed record. Neither
    // the number nor the order of records may depend on an omitted input.
    pub(super) fn mask_display(
        &mut self,
        view: ViewId,
        display: &Clearance,
        query: &QueryDef,
        params: &mut [(ParameterId, (&Parameter, Datum))],
    ) -> Result<Mask, Refusal> {
        let plan = self.evaluator.plan();
        let holes = plan
            .templates
            .values()
            .filter(|t| t.view == view)
            .flat_map(|t| {
                let links = t.holes.values().filter(|h| {
                    matches!(
                        h.sink,
                        SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
                    )
                });
                let members = crate::client::projected::member_holes(t).map(|h| &t.holes[&h]);
                links.chain(members)
            })
            .map(|h| h.field.0)
            .collect::<std::collections::BTreeSet<_>>();
        let mut mask = Mask::default();
        let end = query.output.node.0 as usize;
        if holes.is_empty() {
            return Ok(mask);
        }
        if let Operator::Map {
            function,
            sub_key: None,
            ..
        }
        | Operator::Project {
            function,
            filter: false,
            ..
        } = query.nodes[end].operator
        {
            let body = &plan.functions[function.0 as usize].body;
            self.charge(body.instructions.len())?;
            // Shared values keep their normal checks, and so must meet the
            // same restrictions as the function that uses them.
            let mut received = None;
            if let Operator::Project {
                sources, arguments, ..
            } = &query.nodes[end].operator
                && let Some(shared) = QueryArgument::shared_function(arguments)
            {
                let body = &plan.functions[shared.0 as usize].body;
                self.charge(body.instructions.len())?;
                let packed = packed_values(body);
                if display_reads(body, &Default::default(), packed).is_none() {
                    return Ok(mask);
                }
                // The record is the last value that the rows share.
                let last = sources.len() + arguments.len() - 1;
                received = packed.map(|_| ValueId(last as u32));
            }
            mask.reads = display_reads(body, &holes, received).map(|slots| {
                Rc::new(crate::runtime::DisplayReads {
                    slots,
                    display: display.clone(),
                })
            });
            return Ok(mask);
        }
        if !query.nodes[..end]
            .iter()
            .all(|n| matches!(n.operator, Operator::Scan { .. } | Operator::PerRow { .. }))
        {
            return Ok(mask);
        }
        let (sources, arguments, function) = match &query.nodes[end].operator {
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } => (sources, arguments.as_slice(), function),
            Operator::Apply { sources, function } => (sources, &[][..], function),
            _ => return Ok(mask),
        };
        let clearance = self.evaluator.session.clearance();
        let mut hidden = Vec::new();
        for source in sources {
            let index = source.node.0 as usize;
            let relation = match query.nodes[index].operator {
                Operator::Scan { relation } => relation,
                // An instance keeps its normal checks. The row that it belongs to
                // has a scan of its own, which stays.
                Operator::PerRow { .. } => {
                    hidden.push(false);
                    continue;
                }
                _ => return Err(Refusal::InvalidInput),
            };
            let label = cfc::membership(self.evaluator.world, relation, self.labels)?;
            let denied = !self
                .labels
                .can_access_id(clearance, &label)
                .map_err(|_| Refusal::Refused)?
                || !self
                    .labels
                    .can_access_id(display, &label)
                    .map_err(|_| Refusal::Refused)?;
            if denied {
                mask.scans.push(index);
            }
            hidden.push(denied);
        }
        let mut denied = std::collections::BTreeSet::new();
        for (id, (param, datum)) in params {
            if !cfc::readable(datum, clearance, self.labels).map_err(|_| Refusal::Refused)?
                || !cfc::readable(datum, display, self.labels).map_err(|_| Refusal::Refused)?
            {
                denied.insert(*id);
                // These placeholders stay within the function. The checked
                // projection erases every affected field before windowing.
                *datum = Datum::new(
                    match plan.types[param.ty.0 as usize] {
                        TypeDef::String => Value::Text("".into()),
                        TypeDef::Number => Value::Number(Number::new(0.0)),
                        TypeDef::Bool => Value::Bool(false),
                        TypeDef::Optional { .. } => Value::Undefined,
                        TypeDef::Reference {
                            kind: RefKind::Instance { .. },
                        } => Value::Reference(Reference::Handle(Id::from_bytes([0; 32]))),
                        TypeDef::Reference {
                            kind: RefKind::RowRef { row_type },
                        } => {
                            let (&relation, _) = plan
                                .relations
                                .iter()
                                .find(|(_, def)| def.row_type == row_type)
                                .ok_or(Refusal::InvalidInput)?;
                            Value::Reference(Reference::Row(RowKey {
                                relation,
                                id: Id::from_bytes([0; 32]),
                            }))
                        }
                        _ => return Err(Refusal::Refused),
                    },
                    self.labels.public(),
                );
            }
        }
        if denied.is_empty() && mask.scans.is_empty() {
            return Ok(mask);
        }
        for arg in arguments {
            hidden.push(match arg {
                QueryArgument::Parameter { id } => denied.contains(id),
                QueryArgument::Constant { .. } => false,
                _ => return Err(Refusal::Refused),
            });
        }
        let body = &plan.functions[function.0 as usize].body;
        self.charge(body.instructions.len())?;
        mask.fields = masked_fields(body, hidden, false)?;
        if mask.fields.iter().any(|id| !holes.contains(id)) {
            return Err(Refusal::Refused);
        }
        Ok(mask)
    }
}

// Follow only pure scalar expressions into the final single-record literal.
// An unsupported instruction or another result shape fails closed.
fn masked_fields(body: &Block, mut hidden: Vec<bool>, editors: bool) -> Result<Vec<u32>, Refusal> {
    use Operation::*;
    if hidden.len() != body.parameters.len() {
        return Err(Refusal::InvalidInput);
    }
    let [prefix @ .., record, array] = body.instructions.as_slice() else {
        return Err(Refusal::Refused);
    };
    mask_dependencies(prefix, &mut hidden, editors)?;
    if let RecordNew { fields } = &record.operation
        && let ArrayNew { elements } = &array.operation
        && elements.as_slice() == [ValueId(hidden.len() as u32)]
        && matches!(body.exit, Exit::Return { value: Some(v) } if v.0 as usize == hidden.len()+1)
    {
        return Ok(fields
            .iter()
            .filter(|e| hidden[e.value.0 as usize])
            .map(|e| e.field)
            .collect());
    }
    Err(Refusal::Refused)
}

/// A hidden value can supply an editor's text, but even inside a nested
/// arm it must never choose which part of the page a person sees.
fn mask_dependencies(
    instructions: &[Instruction],
    hidden: &mut Vec<bool>,
    editors: bool,
) -> Result<(), Refusal> {
    use Operation::*;
    for instr in instructions {
        let denied = |id: &ValueId| hidden.get(id.0 as usize).copied().unwrap_or(true);
        let affected = match &instr.operation {
            FieldGet { reference } if editors => denied(reference),
            Constant { .. } | OptionalNone | Null => false,
            Library { arguments, .. } => arguments.iter().any(denied),
            RecordNew { fields } => fields.iter().any(|entry| denied(&entry.value)),
            If { condition, yes, no } => {
                if editors {
                    if denied(condition) {
                        return Err(Refusal::Refused);
                    }
                    for arm in [yes, no] {
                        let mut args: Vec<_> = arm.arguments.iter().map(denied).collect();
                        if args.contains(&true) {
                            if !matches!(arm.body.exit, Exit::Yield { .. } | Exit::Return { .. }) {
                                return Err(Refusal::Refused);
                            }
                            mask_dependencies(&arm.body.instructions, &mut args, true)?;
                        }
                    }
                }
                denied(condition) || yes.arguments.iter().chain(&no.arguments).any(denied)
            }
            NumberCompare { left, right, .. }
            | NumberArithmetic { left, right, .. }
            | ArrayGet {
                array: left,
                index: right,
                ..
            } => denied(left) || denied(right),
            OptionalSome { value }
            | OptionalGet { value }
            | OptionalIsSome { value }
            | Convert { value, .. }
            | ArrayLen { array: value }
            | RecordGet { record: value, .. }
            | Not { value } => denied(value),
            _ => return Err(Refusal::Refused),
        };
        if instr.result.is_none() {
            return Err(Refusal::Refused);
        }
        hidden.push(affected);
    }
    Ok(())
}

// A record that rows receive as their last shared value. The compiler puts
// the values into it that exceed the parameters of a row's function. A record
// that the author wrote can stand in the same place, and the same rules hold.
fn packed_values(body: &Block) -> Option<ValueId> {
    let [.., packed, result] = body.instructions.as_slice() else {
        return None;
    };
    let id = ValueId((body.parameters.len() + body.instructions.len() - 2) as u32);
    (matches!(packed.operation, Operation::RecordNew { .. })
        && matches!(&result.operation, Operation::RecordNew { fields }
            if fields.last().is_some_and(|entry| entry.value == id)))
    .then_some(id)
}

// Only terminal RowGet instructions feeding the returned record directly may
// omit a read. A second use in any computation keeps the normal read checks.
// Putting shared values into the `packed` record and taking them out reads no
// row, and a value from it keeps its normal checks, as a parameter does.
fn display_reads(
    body: &Block,
    holes: &std::collections::BTreeSet<u32>,
    packed: Option<ValueId>,
) -> Option<Vec<bool>> {
    use Operation::*;
    let (record, prefix) = body.instructions.split_last()?;
    let RecordNew { fields } = &record.operation else {
        return None;
    };
    let base = body.parameters.len();
    if !matches!(body.exit, Exit::Return{value:Some(id)} if id.0 as usize == base + prefix.len()) {
        return None;
    }
    let mut omit = vec![false; base + prefix.len()];
    for entry in fields {
        omit[entry.value.0 as usize] = holes.contains(&entry.field);
    }
    for entry in fields {
        if !holes.contains(&entry.field) {
            omit[entry.value.0 as usize] = false;
        }
    }
    for (i, instruction) in prefix.iter().enumerate() {
        instruction.result?;
        let id = ValueId((base + i) as u32);
        let mut used = |v: &ValueId| omit[v.0 as usize] = false;
        match &instruction.operation {
            RowGet { row, .. } | RowResolve { row, .. } => used(row),
            Constant { .. } | OptionalNone | Null => {}
            RecordNew { fields } if packed == Some(id) => {
                fields.iter().for_each(|entry| used(&entry.value));
            }
            RecordGet { record, .. } if packed == Some(*record) => used(&id),
            Library { arguments, .. } => arguments.iter().for_each(used),
            OptionalSome { value }
            | OptionalGet { value }
            | OptionalIsSome { value }
            | Convert { value, .. }
            | Not { value } => used(value),
            NumberCompare { left, right, .. } | NumberArithmetic { left, right, .. } => {
                used(left);
                used(right);
            }
            _ => return None,
        }
    }
    Some(omit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::{ArrayLen, RecordGet, RecordNew, RowGet};

    fn block(parameters: usize, operations: Vec<Operation>) -> Block {
        let ty = TypeId(0);
        Block {
            parameters: vec![ty; parameters],
            result: Some(ty),
            exit: Exit::Return {
                value: Some(ValueId((parameters + operations.len() - 1) as u32)),
            },
            instructions: operations
                .into_iter()
                .map(|operation| Instruction {
                    result: Some(ty),
                    operation,
                })
                .collect(),
        }
    }

    fn record(values: &[u32]) -> Operation {
        let entry = |(field, &value)| RecordEntry {
            field,
            value: ValueId(value),
        };
        RecordNew {
            fields: (0..).zip(values).map(entry).collect(),
        }
    }

    #[test]
    fn an_editor_can_mask_its_text_only_when_its_conditions_are_readable() {
        let choose = |condition, inner| {
            let arm = Box::new(Arm {
                arguments: vec![ValueId(0), ValueId(1)],
                body: block(2, vec![inner]),
            });
            Operation::If {
                condition: ValueId(condition),
                yes: arm.clone(),
                no: arm,
            }
        };
        let text = Operation::FieldGet {
            reference: ValueId(1),
        };
        let page = |choice| {
            block(
                2,
                vec![
                    choice,
                    record(&[2]),
                    Operation::ArrayNew {
                        elements: vec![ValueId(3)],
                    },
                ],
            )
        };
        let mask = |choice| masked_fields(&page(choice), vec![false, true], true);
        assert_eq!(mask(choose(0, text.clone())), Ok(vec![0]));
        assert_eq!(mask(choose(1, text.clone())), Err(Refusal::Refused));
        assert_eq!(mask(choose(0, choose(1, text))), Err(Refusal::Refused));
    }

    #[test]
    fn a_link_can_be_omitted_beside_shared_values_in_a_record() {
        // The rows share both inputs, one of them in a record.
        let shared = block(2, vec![record(&[1]), record(&[0, 2])]);
        let packed = packed_values(&shared);
        assert_eq!(packed, Some(ValueId(2)));
        assert!(display_reads(&shared, &Default::default(), packed).is_some());
        // The parameters are the shared value, the record and the row.
        let get = |field| RowGet {
            row: ValueId(2),
            field: FieldId(field),
        };
        let unpack = |record| RecordGet {
            record: ValueId(record),
            field: 0,
        };
        let holes = [2].into();
        let row = |record_id| {
            let operations = vec![unpack(record_id), get(0), get(1), record(&[3, 4, 5])];
            block(3, operations)
        };
        let omitted = display_reads(&row(1), &holes, Some(ValueId(1))).unwrap();
        // Only the column of the link may go without its value.
        assert_eq!(omitted, [false, false, false, false, false, true]);
        // A shared value in the place of a link is never omitted.
        let omitted = display_reads(&row(1), &[0].into(), Some(ValueId(1))).unwrap();
        assert_eq!(omitted, [false; 6]);
        // Any other record keeps the normal checks.
        assert_eq!(display_reads(&row(0), &holes, Some(ValueId(1))), None);
        assert_eq!(display_reads(&row(1), &holes, None), None);
    }

    #[test]
    fn a_record_that_rows_do_not_receive_is_no_packed_record() {
        let length = ArrayLen { array: ValueId(0) };
        for operations in [
            vec![record(&[0])],
            vec![length, record(&[0, 1])],
            vec![record(&[0]), record(&[1, 0])],
        ] {
            assert_eq!(packed_values(&block(1, operations)), None);
        }
    }
}
