//! Windowed, labeled view outputs kept separately from the handler image.

use super::*;
use crate::{
    Reference,
    eval::{OutputRow, QueryOutput},
    runtime::QueryOrder,
};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::schema::Value as Stored;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub existence: Label,
    pub rows: Vec<Row>,
}
/// Zero is the subscription window. Positive ordinals identify distinct
/// list windows in the verified template table, shared by both builds.
pub type Slot = (ViewId, u32);
pub type Image = PlanTable<Slot, Output>;
pub type Changes = PlanTable<Slot, Vec<Edit>>;
pub type Delivered = PlanTable<(QueryId, u32), QueryOutput>;

pub fn window_id(plan: &ExecutablePlan, window: &Window) -> Result<u32, Refusal> {
    let mut index = 0;
    for template in plan.templates.values() {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::List { window: w, .. } => {
                    index += 1;
                    if w == window {
                        return Ok(index);
                    }
                }
                _ => {}
            }
        }
    }
    Err(Refusal::Missing)
}
pub type Frames = PlanTable<u32, Changes>;

/// An invocation reserved for refreshing ephemeral view parameters.
pub const REFRESH: VerbId = VerbId(u32::MAX);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: Id,
    pub label: Label,
    pub fields: PlanTable<u32, Field>,
}

/// Nested values retain their own labels in pre-order. Reference targets
/// carry their type identity without requiring their storage rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub wrapped: bool,
    pub value: Option<Stored>,
    pub labels: Vec<Label>,
    pub references: PlanTable<[u8; 32], RelationId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Existence(Label),
    Remove(Id),
    Place {
        id: Id,
        at: u32,
    },
    Update {
        id: Id,
        label: Option<Label>,
        fields: PlanTable<u32, Option<Field>>,
    },
}

fn portable(labels: &LabelDictionary, label: &TimedLabel) -> Result<Label, Refusal> {
    let shape = labels.resolve(label).map_err(|_| Refusal::Refused)?;
    if !shape.exchange_units().is_empty() {
        return Err(Refusal::Refused);
    }
    Ok(Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

impl Field {
    fn collect(&mut self, value: &Datum, labels: &LabelDictionary) -> Result<(), Refusal> {
        self.labels.push(portable(labels, &value.label)?);
        if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
            &*value.value
        {
            self.references.insert(*key.id.as_bytes(), key.relation);
        }
        for child in value.children() {
            self.collect(child, labels)?;
        }
        Ok(())
    }

    pub fn pack(
        plan: &ExecutablePlan,
        ty: &FieldType,
        datum: &Datum,
        labels: &LabelDictionary,
    ) -> Result<Self, Refusal> {
        let mut field = Self {
            wrapped: ty.optional
                && matches!(*datum.value, Value::Some(_))
                && !matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. }),
            value: if *datum.value == Value::Undefined {
                None
            } else {
                Some(encode_field(plan, ty.ty, datum)?)
            },
            labels: vec![],
            references: Default::default(),
        };
        field.collect(datum, labels)?;
        Ok(field)
    }

    pub fn restore(
        &self,
        plan: &ExecutablePlan,
        ty: &FieldType,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        let mut value = match &self.value {
            Some(stored) => image::decode(
                plan,
                ty.ty,
                stored.clone(),
                &labels.public(),
                &self.references,
                0,
            )?,
            None => Datum::new(Value::Undefined, labels.public()),
        };
        fn visit(
            value: &mut Datum,
            classes: &mut std::slice::Iter<Label>,
            labels: &mut LabelDictionary,
        ) -> Result<(), Refusal> {
            value.label = labels
                .intern(classes.next().ok_or(Refusal::InvalidInput)?.clone())
                .map_err(|_| Refusal::Refused)?;
            match Rc::make_mut(&mut value.value) {
                Value::Some(child) | Value::Union { payload: child, .. } => {
                    visit(child, classes, labels)?
                }
                Value::Array(items) => {
                    for item in items {
                        visit(item, classes, labels)?
                    }
                }
                Value::Record(items) => {
                    for item in items.values_mut() {
                        visit(item, classes, labels)?
                    }
                }
                _ => {}
            }
            Ok(())
        }
        if !valid_input(plan, ty, &value) {
            return Err(Refusal::InvalidInput);
        }
        // An optional column can have an explicit presence wrapper with
        // its own label. Durable storage erases that wrapper.
        if self.wrapped {
            if !ty.optional || self.value.is_none() {
                return Err(Refusal::InvalidInput);
            }
            value = Datum::new(Value::Some(value), labels.public());
        }
        let mut classes = self.labels.iter();
        visit(&mut value, &mut classes, labels)?;
        if classes.next().is_some() {
            return Err(Refusal::InvalidInput);
        }
        Ok(value)
    }
}

fn columns(plan: &ExecutablePlan, id: ViewId) -> Result<&PlanTable<FieldId, FieldType>, Refusal> {
    let view = plan.views.get(&id).ok_or(Refusal::Missing)?;
    let TypeDef::Row { fields } = &plan.types[view.row_type.0 as usize] else {
        return Err(Refusal::InvalidInput);
    };
    Ok(fields)
}

/// Checks the complete view result against both clearances before packing.
pub fn pack(
    evaluator: &Evaluator,
    display: &Clearance,
    id: ViewId,
    output: &QueryOutput,
    labels: &mut LabelDictionary,
) -> Result<Output, Refusal> {
    let plan = evaluator.plan();
    let types = columns(plan, id)?;
    for clearance in [evaluator.session.clearance(), display] {
        if !labels
            .can_access_id(clearance, &output.existence)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
    }
    let rows = output
        .rows
        .iter()
        .map(|row| {
            for clearance in [evaluator.session.clearance(), display] {
                if !crate::cfc::readable(&row.record, clearance, labels)
                    .map_err(|_| Refusal::Refused)?
                {
                    return Err(Refusal::Refused);
                }
            }
            let mut fields = PlanTable::new();
            for (&id, datum) in row.fields()? {
                let ty = types.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?;
                let field = Field::pack(plan, ty, datum, labels)?;
                fields.insert(id, field);
            }
            Ok(Row {
                id: row.id,
                label: portable(labels, &row.record.label)?,
                fields,
            })
        })
        .collect::<Result<_, Refusal>>()?;
    Ok(Output {
        existence: portable(labels, &output.existence)?,
        rows,
    })
}

pub fn restore(
    plan: &ExecutablePlan,
    image: &Image,
    labels: &mut LabelDictionary,
) -> Result<Delivered, Refusal> {
    let mut outputs = PlanTable::new();
    for (&(id, window), rows) in image {
        let types = columns(plan, id)?;
        let mut output = QueryOutput {
            rows: Vec::new(),
            existence: labels
                .intern(rows.existence.clone())
                .map_err(|_| Refusal::Refused)?,
            cursors: Default::default(),
        };
        for (i, row) in rows.rows.iter().enumerate() {
            let mut fields = PlanTable::new();
            for (&key, field) in &row.fields {
                let ty = types.get(&FieldId(key)).ok_or(Refusal::InvalidInput)?;
                fields.insert(key, field.restore(plan, ty, labels)?);
            }
            let label = labels
                .intern(row.label.clone())
                .map_err(|_| Refusal::Refused)?;
            let record = Datum::new(Value::Record(fields), label);
            if types
                .iter()
                .any(|(key, ty)| !ty.optional && !row.fields.contains_key(&key.0))
            {
                return Err(Refusal::InvalidInput);
            }
            output.rows.push(OutputRow {
                id: row.id,
                record,
                order: Rc::new(QueryOrder::Ordinal(i as u64)),
            });
        }
        let key = (plan.views[&id].query, window);
        if !output.rows.is_empty() || !outputs.contains_key(&key) {
            outputs.insert(key, output);
        }
    }
    Ok(outputs)
}

/// Checks the selected sinks against the actual session controls, including
/// selectors whose values differ from the plan's initial values.
pub fn check(
    evaluator: Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &Image,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let delivered = restore(evaluator.plan(), image, labels)?;
    let sub = Subscription {
        space: request.space.clone(),
        instance: request.instance.clone(),
        plan: request.plan,
        view: request.view,
        session: evaluator.session.clone(),
        display,
        parameters: request
            .params
            .iter()
            .map(|p| crate::eval::constant_datum(p, &labels.public()))
            .collect(),
        window: if image.contains_key(&(request.view, 0)) {
            Default::default()
        } else {
            request.window.clone()
        },
    };
    let evaluator = Evaluator {
        delivered: Some(&delivered),
        ..evaluator
    };
    crate::subs::check_projection(&evaluator, &sub, labels, BUDGET)
}

/// Visits only lists in the selected region arms, using the renderer's own
/// selector and traversal rules. Region templates inherit their owning row.
pub fn walk(
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    mut read: impl FnMut(ViewId, Option<&Window>) -> Result<Vec<OutputRow>, Refusal>,
) -> Result<(), Refusal> {
    let root = read(request.view, None)?;
    render::scene(
        plan,
        request.plan,
        request.view,
        &root,
        &mut read,
        &mut |_, _, v| Ok(Some(v.clone())),
    )?;
    Ok(())
}

/// Emits positions only for rows that enter or move. An insertion at the
/// front leaves the whole common suffix implicit.
pub fn diff(old: &Image, next: &Image) -> Changes {
    let mut result = Changes::new();
    for id in old
        .keys()
        .chain(next.keys())
        .copied()
        .collect::<PlanSet<_>>()
    {
        let before = old.get(&id).map_or(&[][..], |o| o.rows.as_slice());
        let after = next.get(&id).map_or(&[][..], |o| o.rows.as_slice());
        let previous = before.iter().map(|r| (r.id, r)).collect::<PlanMap<_, _>>();
        let remaining = after.iter().map(|r| r.id).collect::<PlanSet<_>>();
        let mut edits = vec![];
        let existence = next
            .get(&id)
            .map(|o| o.existence.clone())
            .unwrap_or_default();
        if old.get(&id).is_none_or(|o| o.existence != existence) {
            edits.push(Edit::Existence(existence));
        }
        let mut order = vec![];
        for r in before {
            if remaining.contains(&r.id) {
                order.push(r.id)
            } else {
                edits.push(Edit::Remove(r.id))
            }
        }
        for (i, row) in after.iter().enumerate() {
            if order.get(i) != Some(&row.id) {
                if let Some(pos) = order[i..].iter().position(|x| *x == row.id) {
                    order.remove(i + pos);
                }
                order.insert(i, row.id);
                edits.push(Edit::Place {
                    id: row.id,
                    at: i as u32,
                });
            }
            let prior = previous.get(&row.id);
            let label = prior
                .is_none_or(|p| p.label != row.label)
                .then(|| row.label.clone());
            let mut fields = PlanTable::new();
            for (&k, v) in &row.fields {
                if prior.and_then(|p| p.fields.get(&k)) != Some(v) {
                    fields.insert(k, Some(v.clone()));
                }
            }
            if let Some(prior) = prior {
                for k in prior.fields.keys().filter(|k| !row.fields.contains_key(k)) {
                    fields.insert(*k, None);
                }
            }
            if label.is_some() || !fields.is_empty() {
                edits.push(Edit::Update {
                    id: row.id,
                    label,
                    fields,
                });
            }
        }
        if !edits.is_empty() || !old.contains_key(&id) {
            result.insert(id, edits);
        }
    }
    result
}

pub(super) fn apply(image: &mut Image, changes: &Changes) -> Result<(), Refusal> {
    for (&view, edits) in changes {
        let output = image.entry(view).or_default();
        let rows = &mut output.rows;
        let mut order = rows.iter().map(|r| r.id).collect::<Vec<_>>();
        // Reserve a slot for every updated ID before applying edits. Taking
        // a row empties its slot without shifting all the remaining rows.
        let updates = edits.iter().filter_map(|edit| match edit {
            Edit::Update { id, .. } => Some((*id, None)),
            _ => None,
        });
        let mut by_id: PlanMap<_, _> = updates
            .chain(std::mem::take(rows).into_iter().map(|r| (r.id, Some(r))))
            .collect();
        // The order is independent of the identity map.
        for edit in edits {
            match edit {
                Edit::Existence(label) => output.existence = label.clone(),
                Edit::Remove(id) => {
                    by_id
                        .get_mut(id)
                        .and_then(Option::take)
                        .ok_or(Refusal::InvalidInput)?;
                    order.retain(|x| x != id);
                }
                Edit::Place { id, at } => {
                    if by_id.get(id).is_some_and(Option::is_some) {
                        order.retain(|x| x != id);
                    }
                    if *at as usize > order.len() || order.len() >= MAX_ROWS {
                        return Err(Refusal::InvalidInput);
                    }
                    order.insert(*at as usize, *id);
                }
                Edit::Update { id, label, fields } => {
                    let slot = by_id.get_mut(id).ok_or(Refusal::InvalidInput)?;
                    let row = match slot {
                        Some(row) => row,
                        None => slot.insert(Row {
                            id: *id,
                            label: label.clone().ok_or(Refusal::InvalidInput)?,
                            fields: Default::default(),
                        }),
                    };
                    if let Some(label) = label {
                        row.label = label.clone();
                    }
                    for (&k, v) in fields {
                        if let Some(v) = v {
                            row.fields.insert(k, v.clone());
                        } else {
                            row.fields.remove(&k).ok_or(Refusal::InvalidInput)?;
                        }
                    }
                }
            }
        }
        for key in order {
            rows.push(
                by_id
                    .get_mut(&key)
                    .and_then(Option::take)
                    .ok_or(Refusal::InvalidInput)?,
            );
        }
        if by_id.values().any(Option::is_some) {
            return Err(Refusal::InvalidInput);
        }
    }
    Ok(())
}

/// A local parent matters to a remote read only when a region can mount
/// a list. Ordinary sibling input holes remain local to the browser.
pub fn controllers(
    plan: &ExecutablePlan,
    root: ViewId,
    remote: impl Iterator<Item = ViewId>,
) -> PlanKeys<ViewId> {
    let mut result = remote.collect::<PlanKeys<_>>();
    if result.is_empty() {
        return result;
    }
    let mut templates = plan.views[&root]
        .template
        .into_iter()
        .map(|t| (root, t, false))
        .collect::<Vec<_>>();
    let mut seen = PlanSet::new();
    while let Some((owner, id, conditional)) = templates.pop() {
        if !seen.insert((owner, id, conditional)) {
            continue;
        }
        let mut nodes = vec![&plan.templates[&id].root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::Region { arms, default, .. } => {
                    templates.extend(arms.values().chain(default).map(|t| (owner, *t, true)))
                }
                TemplateNode::List { view, item, .. } => {
                    if conditional {
                        result.insert(owner);
                    }
                    templates.push((*view, *item, false));
                }
                _ => {}
            }
        }
    }
    result
}

pub fn session_fields(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    views: impl Iterator<Item = ViewId>,
) -> PlanKeys<FieldUse> {
    let mut pending = views.collect::<Vec<_>>();
    let mut seen = PlanSet::new();
    let mut fields = PlanKeys::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        for input in &plan.views[&id].inputs {
            match input {
                ViewInput::View { view } => pending.push(*view),
                ViewInput::Binding { input } => {
                    if let Some(field) = policy.inputs.get(input)
                        && plan.relations[&field.relation].scope == Scope::PerSession
                    {
                        fields.insert(field.clone());
                    }
                }
                _ => {}
            }
        }
    }
    fields
}

/// A projection can copy a session input directly into both a hole and a
/// captured event argument. Keep those copies in sync between keystrokes
/// and the next confirmed window. Computed values remain server-owned.
pub(super) fn overlay(
    evaluator: &Evaluator,
    policy: &BrowserPolicy,
    outputs: &mut Delivered,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let plan = evaluator.plan();
    for ((id, _), output) in outputs.iter_mut() {
        let query = &plan.queries[id];
        let Operator::Project {
            function,
            arguments,
            sources,
            filter: false,
            ..
        } = &query.nodes[query.output.node.0 as usize].operator
        else {
            continue;
        };
        let body = &plan.functions[function.0 as usize].body;
        let Exit::Return { value: Some(root) } = body.exit else {
            continue;
        };
        let mut copies = PlanMap::new();
        for (i, arg) in arguments.iter().enumerate() {
            if let QueryArgument::Parameter { id } = arg
                && let Some(Parameter {
                    source: ParameterSource::Input { input },
                    ..
                }) = query.parameters.iter().find(|p| p.id == *id)
                && let Some(field) = policy.inputs.get(input)
                && plan.relations[&field.relation].scope == Scope::PerSession
            {
                copies.insert(
                    ValueId((sources.len() + i) as u32),
                    evaluator.input(*input, labels)?,
                );
            }
        }
        if !copies.is_empty() {
            for row in &mut output.rows {
                replace(body, root, &mut row.record, &copies, labels)?;
            }
        }
    }
    Ok(())
}

fn replace(
    body: &Block,
    slot: ValueId,
    datum: &mut Datum,
    copies: &PlanMap<ValueId, Datum>,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    if let Some(input) = copies.get(&slot) {
        let label = labels
            .join_ids(&input.label, &datum.label)
            .map_err(|_| Refusal::Refused)?;
        *datum = Datum::new((*input.value).clone(), label);
        return Ok(());
    }
    let Some(index) = (slot.0 as usize).checked_sub(body.parameters.len()) else {
        return Ok(());
    };
    let Some(instruction) = body.instructions.get(index) else {
        return Ok(());
    };
    match (&instruction.operation, Rc::make_mut(&mut datum.value)) {
        (Operation::RecordNew { fields }, Value::Record(record)) => {
            for entry in fields {
                if let Some(child) = record.get_mut(&entry.field) {
                    replace(body, entry.value, child, copies, labels)?;
                }
            }
        }
        (Operation::ArrayNew { elements }, Value::Array(items))
            if items.len() == elements.len() =>
        {
            for (&slot, child) in elements.iter().zip(items) {
                replace(body, slot, child, copies, labels)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(count: u8) -> Image {
        let rows = (0..count)
            .map(|n| Row {
                id: Id::from_bytes([n; 32]),
                label: Label::default(),
                fields: Default::default(),
            })
            .collect();
        PlanTable::from([(
            (ViewId(1), 0),
            Output {
                rows,
                ..Default::default()
            },
        )])
    }

    #[test]
    fn growing_a_window_transmits_only_the_suffix() {
        let mut image = window(50);
        let after = window(100);
        let edits = diff(&image, &after);
        let changes = &edits[&(ViewId(1), 0)];
        assert_eq!(changes.len(), 100);
        assert!(
            changes.iter().all(
                |e| matches!(e,Edit::Place{id,..}|Edit::Update{id,..} if id.as_bytes()[0]>=50)
            )
        );
        apply(&mut image, &edits).unwrap();
        assert_eq!(image, after);
        assert!(diff(&image, &after).is_empty());
    }

    #[test]
    fn edits_preserve_moves_labels_and_empty_results() {
        let mut image = window(5);
        let mut next = window(4);
        let output = next.get_mut(&(ViewId(1), 0)).unwrap();
        output.rows.rotate_right(1);
        output.rows[0]
            .label
            .confidentiality
            .push(vec![Atom::User("reader".into())]);
        output.existence = output.rows[0].label.clone();
        let changes = diff(&image, &next);
        apply(&mut image, &changes).unwrap();
        assert_eq!(image, next);
        next.get_mut(&(ViewId(1), 0)).unwrap().rows.clear();
        let changes = diff(&image, &next);
        apply(&mut image, &changes).unwrap();
        assert_eq!(image, next);
    }
}
