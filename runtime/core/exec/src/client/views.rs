//! Windowed, labeled view outputs kept separately from the handler image.

use std::sync::Arc;

use super::*;
use crate::{
    Reference, RowKey,
    availability::{Outcome, Unavailable},
    eval::{OutputRow, QueryOutput},
    runtime::QueryOrder,
};
use commonfabric_core_kernel::Label;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_kernel::links::may_follow;
use commonfabric_core_store::schema::Value as Stored;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub existence: Label,
    /// Why the list could not be computed. It then has no rows, and
    /// `existence` is the label of the failure.
    pub reason: Option<UnavailableReason>,
    pub rows: Vec<Row>,
    pub support: crate::runtime::RowTable<Row>,
    pub(super) members: crate::runtime::RowTable<Row>,
}

impl Output {
    /// The output of a list whose place shows a reason.
    pub fn failed(failure: &Unavailable, labels: &LabelDictionary) -> Result<Self, Refusal> {
        Ok(Self {
            existence: portable(labels, &failure.label)?,
            reason: Some((&failure.reason).into()),
            ..Default::default()
        })
    }
}

pub(super) fn display_column(plan: &ExecutablePlan, id: ViewId, key: u32) -> bool {
    plan.templates.values().filter(|t| t.view == id).any(|t| {
        t.holes.values().any(|h| {
            h.field.0 == key
                && matches!(
                    h.sink,
                    SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
                )
        }) || projected::member_holes(t).any(|h| t.holes[&h].field.0 == key)
    })
}

/// Whether a list of the image shows a reason. Only a page that understands
/// `list-reason` can draw one (CONN-5).
pub fn has_reason(image: &Image) -> bool {
    image.values().any(|output| output.reason.is_some())
}

/// Zero is the subscription window. Positive ordinals identify distinct
/// list windows in the verified template table, shared by both builds.
pub type Slot = (ViewId, u32);
pub type Image = PlanTable<Slot, Output>;
pub type Changes = PlanTable<Slot, Vec<Edit>>;
pub type Delivered = PlanTable<(QueryId, u32), Outcome<QueryOutput>>;

/// Visits regions and lists in slot order, rightmost child first.
fn regions_and_lists(root: &TemplateNode) -> impl Iterator<Item = &TemplateNode> {
    let mut nodes = vec![root];
    std::iter::from_fn(move || {
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::Region { .. } | TemplateNode::List { .. } => return Some(node),
                _ => {}
            }
        }
        None
    })
}

/// Whether a page repeats a template over the rows of this view.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_list_view(plan: &ExecutablePlan, view: ViewId) -> bool {
    plan.templates.values().any(|template| {
        regions_and_lists(&template.root)
            .any(|node| matches!(node, TemplateNode::List { view: list, .. } if *list == view))
    })
}

fn windows(root: &TemplateNode) -> impl Iterator<Item = &Window> {
    regions_and_lists(root).filter_map(|node| match node {
        TemplateNode::List { window, .. } => Some(window),
        _ => None,
    })
}

/// Returns the first matching slot across all templates in the plan.
pub fn window_id(plan: &ExecutablePlan, window: &Window) -> Result<u32, Refusal> {
    let mut index = 0;
    for template in plan.templates.values() {
        for candidate in windows(&template.root) {
            index += 1;
            if candidate == window {
                return Ok(index);
            }
        }
    }
    Err(Refusal::Missing)
}

/// Pairs each list occurrence in renderer order with its projection slot.
pub(super) fn list_windows(
    plan: &ExecutablePlan,
    root: &TemplateNode,
) -> Result<Vec<u32>, Refusal> {
    let mut slots = Vec::new();
    for window in windows(root) {
        slots.push(window_id(plan, window)?);
    }
    slots.reverse();
    Ok(slots)
}

pub type Frames = PlanTable<u32, Changes>;

/// With an absent argument record this marks an ephemeral view refresh.
/// A handler with this ID always has an argument record, even for void.
pub const REFRESH: HandlerId = HandlerId(u32::MAX);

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
    /// Why the column has no value. It then has one label and no `value`.
    pub reason: Option<UnavailableReason>,
    pub value: Option<Stored>,
    pub labels: Vec<Label>,
    pub references: PlanTable<[u8; 32], RelationId>,
}

/// One checked child window. Parent zero denotes the subscription, and
/// positive ordinals refer to earlier entries in the same delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub parent: u32,
    pub template: TemplateId,
    pub row: Id,
    pub slot: u32,
    pub instance: Id,
    pub plan: PlanHash,
    pub view: ViewId,
    /// A message that names a part as unchanged keeps this allocation, and a
    /// paint skips a part that still has it.
    pub changes: Arc<Changes>,
}

/// The slot of an instance or a sub-pattern that the server could not draw
/// (CLIENT-41). `parent` counts as in [`Mount`]. The reason stays on the
/// server, so a viewer cannot tell an instance that is missing from one that is
/// refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undrawn {
    pub parent: u32,
    pub template: TemplateId,
    pub row: Id,
    pub slot: u32,
}

pub type Edit = commonfabric_core_store::schema::projection::Edit<Field>;

/// The label as it is sent, if it has such a form.
pub fn portable(labels: &LabelDictionary, label: &TimedLabel) -> Result<Label, Refusal> {
    let shape = labels.resolve(label).map_err(|_| Refusal::Refused)?;
    if !shape.exchange_units().is_empty() {
        return Err(Refusal::Refused);
    }
    Ok(Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

pub(super) fn joined(v: &Datum, labels: &LabelDictionary) -> Result<Label, Refusal> {
    let mut result = portable(labels, &v.label)?;
    for child in v.children() {
        result = commonfabric_core_kernel::join_labels(&result, &joined(child, labels)?);
    }
    Ok(result)
}

impl Field {
    fn collect(
        &mut self,
        plan: &ExecutablePlan,
        ty: TypeId,
        value: &Datum,
        labels: &LabelDictionary,
    ) -> Result<(), Refusal> {
        let parent = self.labels.len();
        self.labels.push(portable(labels, &value.label)?);
        if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
            &*value.value
        {
            self.references.insert(*key.id.as_bytes(), key.relation);
        }
        let definition = &plan.types[ty.0 as usize];
        if let (TypeDef::Record { fields }, Value::Record(values)) = (definition, &*value.value) {
            for (id, child) in values {
                let field = &fields[id];
                // The wire omits absent optional members. Their absence is
                // observable on the record, so carry the label there without
                // shifting the evidence for every subsequent member.
                if field.optional && matches!(*child.value, Value::Undefined) {
                    self.labels[parent] = commonfabric_core_kernel::join_labels(
                        &self.labels[parent],
                        &portable(labels, &child.label)?,
                    );
                } else {
                    self.collect(plan, field.ty, child, labels)?;
                }
            }
            return Ok(());
        }
        for child in value.children() {
            let child_ty = match (definition, &*value.value) {
                (TypeDef::Array { element }, _) => *element,
                (TypeDef::Optional { value }, _) => *value,
                (TypeDef::Union { cases }, Value::Union { tag, .. }) => cases[tag],
                _ => ty,
            };
            self.collect(plan, child_ty, child, labels)?;
        }
        Ok(())
    }

    pub fn pack(
        plan: &ExecutablePlan,
        ty: &FieldType,
        datum: &Datum,
        labels: &LabelDictionary,
    ) -> Result<Self, Refusal> {
        // The projection carries only a number. Bound inputs stay in the
        // originating world and never become caller-controlled arguments.
        let inner = match &*datum.value {
            Value::Some(v) => v,
            _ => datum,
        };
        if let Value::Reference(Reference::Pattern { use_id, .. }) = &*inner.value {
            return Ok(Self {
                wrapped: matches!(*datum.value, Value::Some(_)),
                reason: None,
                value: Some(Stored::Opaque(use_id.0.to_le_bytes().to_vec())),
                labels: vec![joined(datum, labels)?],
                references: Default::default(),
            });
        }
        let mut field = Self {
            reason: None,
            wrapped: ty.optional
                && matches!(*datum.value, Value::Some(_))
                && !matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. }),
            value: if *datum.value == Value::Undefined {
                None
            } else {
                match encode_field(plan, ty.ty, datum) {
                    Ok(value) => Some(value),
                    // No type holds a reason. A value that contains one is
                    // unavailable as a whole (VIEW-80).
                    Err(error) => {
                        let reason = datum.reason().ok_or(error)?;
                        return Ok(Self {
                            wrapped: false,
                            reason: Some(reason),
                            value: None,
                            labels: vec![joined(datum, labels)?],
                            references: Default::default(),
                        });
                    }
                }
            },
            labels: vec![],
            references: Default::default(),
        };
        field.collect(plan, ty.ty, datum, labels)?;
        Ok(field)
    }

    pub fn restore(
        &self,
        plan: &ExecutablePlan,
        ty: &FieldType,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        if let Some(reason) = self.reason {
            let ([label], None) = (self.labels.as_slice(), &self.value) else {
                return Err(Refusal::InvalidInput);
            };
            let label = labels.intern(label.clone()).map_err(|_| Refusal::Refused)?;
            return Ok(Datum::new(Value::Reason(reason), label));
        }
        let optional = matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. });
        let inner = match plan.types[ty.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty.ty,
        };
        if matches!(
            plan.types[inner.0 as usize],
            TypeDef::Reference {
                kind: RefKind::PatternRef { .. }
            }
        ) && let Some(Stored::Opaque(bytes)) = &self.value
        {
            let [label] = self.labels.as_slice() else {
                return Err(Refusal::InvalidInput);
            };
            let label = labels.intern(label.clone()).map_err(|_| Refusal::Refused)?;
            let use_id = SubPlanUseId(u32::from_le_bytes(
                bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| Refusal::InvalidInput)?,
            ));
            let value = Datum::new(
                Value::Reference(Reference::Pattern {
                    use_id,
                    bindings: Default::default(),
                }),
                label.clone(),
            );
            return match (self.wrapped, optional || ty.optional) {
                (true, true) => Ok(Datum::new(Value::Some(value), label)),
                (false, _) => Ok(value),
                _ => Err(Refusal::InvalidInput),
            };
        }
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
    let mut packed = pack_output(evaluator, display, id, output, labels)?;
    packed.support = application_support(evaluator, display, id, &packed.rows, labels)?;
    Ok(packed)
}

/// Packages the checked view alone when a directory writer resolves all
/// captures. Unselected fields of the referenced rows stay on the server.
pub fn pack_window(
    evaluator: &Evaluator,
    display: &Clearance,
    id: ViewId,
    output: &QueryOutput,
    labels: &mut LabelDictionary,
) -> Result<Output, Refusal> {
    pack_output(evaluator, display, id, output, labels)
}

#[cfg(not(target_arch = "wasm32"))]
impl Field {
    /// Replaces a value by what the browser shows for it, under its labels.
    fn show(&mut self, bytes: Vec<u8>) {
        let label = self
            .labels
            .iter()
            .cloned()
            .reduce(|a, b| commonfabric_core_kernel::join_labels(&a, &b))
            .unwrap_or_default();
        *self = Self {
            value: Some(Stored::Opaque(bytes)),
            labels: vec![label],
            ..withheld()
        };
    }
}

fn withheld() -> Field {
    Field {
        wrapped: false,
        reason: None,
        value: Some(Stored::Opaque(vec![])),
        labels: vec![Label::default()],
        references: Default::default(),
    }
}

/// A root that scans rows to build a single summary needs no window.
#[cfg(not(target_arch = "wasm32"))]
pub fn single_summary(plan: &ExecutablePlan, view: ViewId) -> bool {
    let query = &plan.queries[&plan.views[&view].query];
    let Operator::ApplyWithArguments { function, .. } =
        query.nodes[query.output.node.0 as usize].operator
    else {
        return false;
    };
    let body = &plan.functions[function.0 as usize].body;
    let Exit::Return { value: Some(root) } = body.exit else {
        return false;
    };
    single_record(body, root).is_some() && !has_nested_return(body)
}

#[cfg(not(target_arch = "wasm32"))]
fn constant_column(plan: &ExecutablePlan, view: ViewId, field: FieldId) -> bool {
    let query = &plan.queries[&plan.views[&view].query];
    let function = match query.nodes[query.output.node.0 as usize].operator {
        Operator::Map { function, .. }
        | Operator::Project { function, .. }
        | Operator::Apply { function, .. }
        | Operator::ApplyWithArguments { function, .. } => function,
        _ => return false,
    };
    let body = &plan.functions[function.0 as usize].body;
    let Exit::Return { value: Some(slot) } = body.exit else {
        return false;
    };
    // A nested return can bypass the record constructed for the outer exit.
    if has_nested_return(body) {
        return false;
    }
    let op = |v| producer(body, v).map(|(_, op)| op);
    let record = single_record(body, slot).unwrap_or(slot);
    let Some(Operation::RecordNew { fields }) = op(record) else {
        return false;
    };
    fields
        .iter()
        .any(|e| e.field == field.0 && matches!(op(e.value), Some(Operation::Constant { .. })))
}

#[cfg(not(target_arch = "wasm32"))]
fn has_nested_return(body: &Block) -> bool {
    fn push_nested<'a>(block: &'a Block, pending: &mut Vec<&'a Block>) {
        for instruction in &block.instructions {
            match &instruction.operation {
                Operation::Block { arm } => pending.push(&arm.body),
                Operation::If { yes, no, .. } => pending.extend([&yes.body, &no.body]),
                Operation::Loop { body, .. } => pending.push(body),
                Operation::Switch { arms, default, .. } => {
                    pending.extend(
                        arms.values()
                            .chain(default.iter().map(Box::as_ref))
                            .map(|arm| &arm.body),
                    );
                }
                _ => {}
            }
        }
    }
    let mut pending = Vec::new();
    push_nested(body, &mut pending);
    while let Some(block) = pending.pop() {
        if matches!(block.exit, Exit::Return { .. }) {
            return true;
        }
        push_nested(block, &mut pending);
    }
    false
}

/// Replaces link columns with the checked display values before diffing.
#[cfg(not(target_arch = "wasm32"))]
pub fn release_links(
    plan: &ExecutablePlan,
    viewer: &str,
    image: &mut Image,
    mut address: impl FnMut([u8; 32]) -> Option<String>,
    valid: impl Fn(&str) -> bool,
) {
    for (&(view, _), output) in image {
        let mut released = PlanSet::new();
        for hole in plan
            .templates
            .values()
            .filter(|t| t.view == view)
            .flat_map(|t| t.holes.values())
        {
            if !matches!(hole.sink, SinkClass::InsideLink | SinkClass::OutsideLink)
                || !released.insert(hole.field)
            {
                continue;
            }
            let constant = constant_column(plan, view, hole.field);
            for row in &mut output.rows {
                let Some(field) = row.fields.get_mut(&hole.field.0) else {
                    continue;
                };
                // The viewer may read the reason, which holds no address.
                if field.reason.is_some() {
                    continue;
                }
                let value = match (&hole.sink, &field.value) {
                    (SinkClass::InsideLink, Some(Stored::Ref(id))) => address(*id),
                    (SinkClass::OutsideLink, Some(Stored::Text(bytes))) => {
                        // A browser also ignores spaces around an address.
                        std::str::from_utf8(bytes)
                            .ok()
                            .map(str::trim_ascii)
                            .filter(|url| {
                                valid(url) && may_follow(url, &field.labels, viewer, constant)
                            })
                            .map(str::to_owned)
                    }
                    _ => None,
                };
                if let Some(value) = value {
                    field.show(value.into_bytes());
                } else {
                    *field = withheld();
                }
            }
        }
    }
}

/// What a page may do with an instance that it shows (CLIENT-41).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Opening {
    /// It opens after an act of the person.
    Asks,
    /// The page opens it. Everybody may know what chose it.
    Public,
    /// The page opens it. A private value chose it, so its subscription says so
    /// (`Choice::Private`).
    Private,
}

/// The address of an instance that a page shows, which the page opens with a
/// subscription of its own (CLIENT-41).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartAddress {
    pub opening: Opening,
    pub address: String,
}

impl PartAddress {
    #[cfg(not(target_arch = "wasm32"))]
    fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![self.opening as u8];
        bytes.extend(self.address.as_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (opening, address) = bytes.split_first()?;
        Some(Self {
            opening: match opening {
                0 => Opening::Asks,
                1 => Opening::Public,
                2 => Opening::Private,
                _ => return None,
            },
            address: String::from_utf8(address.to_vec()).ok()?,
        })
    }
}

/// The addresses of the parts in one image, by view, row and column.
#[cfg(not(target_arch = "wasm32"))]
pub type PartAddresses = PlanMap<(ViewId, Id, FieldId), PartAddress>;

/// Replaces the reference to each part by the address that the page opens. A
/// part that the page does not show has no address and keeps its reference.
#[cfg(not(target_arch = "wasm32"))]
pub fn release_parts(image: &mut Image, parts: &PartAddresses) {
    if parts.is_empty() {
        return;
    }
    for (&(view, _), output) in image {
        for row in &mut output.rows {
            for (&column, field) in &mut row.fields {
                if let Some(part) = parts.get(&(view, row.id, FieldId(column))) {
                    field.show(part.encode());
                }
            }
        }
    }
}

/// Empties each column that only the parts of the page read, where the server
/// draws the parts. A part's own window has the values that it shows. A value
/// that cannot be read or packed stays. Returns whether a column changed.
#[cfg(not(target_arch = "wasm32"))]
pub fn empty_captures(
    plan: &ExecutablePlan,
    image: &mut Image,
    labels: &mut LabelDictionary,
) -> bool {
    let mut changed = false;
    let mut captures = PlanTable::new();
    for (&(id, _), output) in image {
        let Ok(types) = columns(plan, id) else {
            continue;
        };
        let captured = captures
            .entry(id)
            .or_insert_with(|| part_captures(plan, plan.views[&id].query));
        for row in &mut output.rows {
            for column in captured.iter() {
                let (Some(field), Some(ty)) = (row.fields.get_mut(&column.0), types.get(column))
                else {
                    continue;
                };
                let Ok(value) = field.restore(plan, ty, labels) else {
                    continue;
                };
                let empty = emptied(plan, ty.ty, ty.optional, &value);
                if empty != value
                    && let Ok(empty) = Field::pack(plan, ty, &empty, labels)
                {
                    *field = empty;
                    changed = true;
                }
            }
        }
    }
    changed
}

/// The least value of a type, under the label of `value`. A value stays as it is
/// if it holds a reference or a file, which a gesture or a fetch can name, or if
/// its parts have different labels, or if its type has no empty value.
#[cfg(not(target_arch = "wasm32"))]
fn emptied(plan: &ExecutablePlan, ty: TypeId, optional: bool, value: &Datum) -> Datum {
    fn plain(value: &Datum, label: &TimedLabel) -> bool {
        let named = matches!(&*value.value, Value::Reference(_) | Value::Blob(_));
        value.label == *label
            && value.reason().is_none()
            && !named
            && value.children().all(|child| plain(child, label))
    }
    let empty = match (&plan.types[ty.0 as usize], &*value.value) {
        _ if !plain(value, &value.label) => return value.clone(),
        (TypeDef::Optional { .. }, _) => Value::Undefined,
        _ if optional => Value::Undefined,
        (TypeDef::Array { .. }, _) => Value::Array(vec![]),
        (TypeDef::String, _) => Value::Text("".into()),
        (TypeDef::Record { fields }, Value::Record(values)) => Value::Record(
            values
                .iter()
                .map(|(&id, value)| match &fields[&id] {
                    // `pack` joins the label of an absent member into the record's.
                    member if member.optional => (id, value.clone()),
                    member => (id, emptied(plan, member.ty, false, value)),
                })
                .collect(),
        ),
        _ => return value.clone(),
    };
    Datum::new(empty, value.label.clone())
}

/// The columns of `query` that applied patterns read and nothing else on the
/// page does. A verb or a query that the page passes to a part belongs to the
/// page, and so does the order of a list.
#[cfg(not(target_arch = "wasm32"))]
fn part_captures(plan: &ExecutablePlan, query: QueryId) -> PlanSet<FieldId> {
    let mut fields = PlanSet::new();
    let mut kept = PlanSet::new();
    let mut functions = Vec::new();
    let mut bindings = Vec::new();
    // The template of another view can hold the list of these rows.
    for node in (plan.templates.values()).flat_map(|t| regions_and_lists(&t.root)) {
        if let TemplateNode::List { view, window, .. } = node
            && plan.views.get(view).is_some_and(|view| view.query == query)
        {
            kept.extend(window.order.iter().filter_map(|key| match key.column {
                OrderColumn::Field { field } => Some(field),
                OrderColumn::InputOrder | OrderColumn::RowIdentity => None,
            }));
        }
    }
    // Views of one query share its rows in the browser.
    let views = plan.views.iter().filter(|(_, view)| view.query == query);
    for (&id, _) in views {
        fields.extend(application_fields(plan, id));
        for template in plan.templates.values().filter(|t| t.view == id) {
            kept.extend(template.holes.values().map(|hole| hole.field));
            let mut nodes = vec![&template.root];
            while let Some(node) = nodes.pop() {
                let (events, children) = match node {
                    TemplateNode::Element {
                        events, children, ..
                    }
                    | TemplateNode::Component {
                        events, children, ..
                    } => (Some(events), children.as_slice()),
                    TemplateNode::Guest { events, .. } => (Some(events), &[][..]),
                    TemplateNode::Fragment { children } => (None, children.as_slice()),
                    TemplateNode::Application {
                        sub_plan,
                        bindings: own,
                    } => {
                        let site = &plan.sub_plans[sub_plan].bindings;
                        let passed = site.values().chain(own.values());
                        bindings.extend(passed.filter(|binding| {
                            matches!(binding, Binding::Verb { .. } | Binding::Query { .. })
                        }));
                        (None, &[][..])
                    }
                    // The holes and the orders above are all that these read.
                    TemplateNode::Text { .. }
                    | TemplateNode::Hole { .. }
                    | TemplateNode::Region { .. }
                    | TemplateNode::List { .. }
                    | TemplateNode::MemberView { .. } => (None, &[][..]),
                };
                nodes.extend(children);
                for event in events.into_iter().flat_map(|events| events.values()) {
                    if event.lookups.iter().any(|lookup| lookup.query == query) {
                        return PlanSet::new();
                    }
                    if let EventBindingTarget::VerbRef { reference }
                    | EventBindingTarget::FieldRef { reference } = &event.target
                    {
                        bindings.push(reference);
                    }
                    let lookups = event.lookups.iter().flat_map(|l| l.parameters.values());
                    for argument in event.arguments.values().chain(lookups) {
                        match argument {
                            EventArgument::Column { field }
                            | EventArgument::GuestRow {
                                collection: field, ..
                            } => {
                                kept.insert(*field);
                            }
                            EventArgument::Compute { function } => functions.push(*function),
                            EventArgument::Handle { .. }
                            | EventArgument::Constant { .. }
                            | EventArgument::Payload { .. } => {}
                        }
                    }
                }
            }
        }
    }
    while let Some(binding) = bindings.pop() {
        match binding {
            Binding::Column { field } | Binding::FieldRef { row: field, .. } => {
                kept.insert(*field);
            }
            Binding::Compute { function } => functions.push(*function),
            Binding::Verb { state, .. } => bindings.extend(state.values()),
            Binding::Query { captured, .. } => bindings.extend(captured.values()),
            Binding::Input { .. }
            | Binding::Constant { .. }
            | Binding::Collection { .. }
            | Binding::Output { .. } => {}
        }
    }
    let Some(functions) = plan.reachable(functions) else {
        return PlanSet::new();
    };
    for function in functions {
        let body = &plan.functions[function.0 as usize].body;
        body.operations(&mut |operation| {
            if let Operation::RowGet { field, .. } = operation {
                kept.insert(*field);
            }
        });
    }
    fields.retain(|field| !kept.contains(field));
    fields
}

/// Withholds each released outside address whose label `admits` refuses. A
/// session with a limit on its reads still gets the rest of the view.
#[cfg(not(target_arch = "wasm32"))]
pub fn withhold_outside_links(
    plan: &ExecutablePlan,
    image: &mut Image,
    admits: impl Fn(&Label) -> bool,
) {
    for hole in plan.templates.values().flat_map(|template| {
        let holes = template.holes.values().map(|hole| (template.view, hole));
        holes.filter(|(_, hole)| hole.sink == SinkClass::OutsideLink)
    }) {
        let (view, hole) = hole;
        for (_, output) in image.range_mut((view, 0)..=(view, u32::MAX)) {
            for row in &mut output.rows {
                if let Some(field) = row.fields.get_mut(&hole.field.0)
                    && !field.labels.iter().all(&admits)
                {
                    *field = withheld();
                }
            }
        }
    }
}

/// The label of an optional value and of its wrappers.
fn wrapped_label(datum: &Datum, labels: &mut LabelDictionary) -> Result<TimedLabel, Refusal> {
    let mut value = datum;
    let mut label = datum.label.clone();
    while let Value::Some(child) = &*value.value {
        label = crate::cfc::join(labels, &label, &child.label)?;
        value = child;
    }
    Ok(label)
}

/// A list supplies the template of its items on the list node itself.
fn row_templates(plan: &ExecutablePlan, id: ViewId) -> Vec<TemplateId> {
    let mut roots: Vec<_> = plan.views[&id].template.into_iter().collect();
    for template in plan.templates.values() {
        for node in regions_and_lists(&template.root) {
            if let TemplateNode::List { view, item, .. } = node
                && *view == id
            {
                roots.push(*item);
            }
        }
    }
    roots
}

/// The arms of a conditional event share a column. Only the selected arm
/// can say which field the control edits.
fn selected_templates(
    plan: &ExecutablePlan,
    roots: &[TemplateId],
    row: &OutputRow,
) -> Result<PlanSet<TemplateId>, Refusal> {
    let fields = row.fields()?;
    let mut pending = roots.to_vec();
    let mut selected = PlanSet::new();
    while let Some(id) = pending.pop() {
        if !selected.insert(id) {
            continue;
        }
        let template = &plan.templates[&id];
        for node in regions_and_lists(&template.root) {
            if let TemplateNode::Region {
                selector,
                arms,
                default,
            } = node
            {
                let field = template.holes[selector].field;
                let arm = fields
                    .get(&field.0)
                    .map_or(*default, |value| render::selected(value, arms, *default));
                pending.extend(arm);
            }
        }
    }
    Ok(selected)
}

fn pack_output(
    evaluator: &Evaluator,
    display: &Clearance,
    id: ViewId,
    output: &QueryOutput,
    labels: &mut LabelDictionary,
) -> Result<Output, Refusal> {
    let plan = evaluator.plan();
    let types = columns(plan, id)?;
    // Direct delivery must apply the declared export floor even when
    // the query reads only public arguments or returns a constant.
    let view = plan.views.get(&id).ok_or(Refusal::InvalidInput)?;
    let existence = if let LabelExpr::Declared { .. } = &view.label {
        let floor = evaluator.view_label(&view.label, view.query, &[], labels)?;
        labels
            .join_ids(&output.existence, &floor)
            .map_err(|_| Refusal::Refused)?
    } else {
        output.existence.clone()
    };
    for clearance in [evaluator.session.clearance(), display] {
        if !labels
            .can_access_id(clearance, &existence)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(crate::cfc::Cause::Clearance.refused());
        }
    }
    // The host sees only the property name in its scalar value pre-check.
    // Intersect all template destinations here, while the tags are available.
    let mut restricted = PlanTable::<_, Vec<_>>::new();
    let mut edited = PlanSet::new();
    let mut bindings = PlanTable::new();
    let mut conditional = PlanSet::new();
    let mut display_only = PlanSet::new();
    let mut members = PlanSet::new();
    for (&template_id, template) in plan.templates.iter().filter(|(_, t)| t.view == id) {
        members.extend(projected::member_holes(template).map(|h| template.holes[&h].field));
        let mut targets = None;
        for (key, hole) in &template.holes {
            if matches!(
                hole.sink,
                SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
            ) {
                display_only.insert(hole.field);
            }
            // An untrusted component cannot receive protected annotation
            // ranges. Use an empty decoration list as the component default.
            if matches!(&hole.sink,SinkClass::ComponentProperty{property} if commonfabric_core_verify::emptied_property(property.index_key()))
                && matches!(plan.types[hole.ty.0 as usize], TypeDef::Array { .. })
            {
                restricted
                    .entry(hole.field)
                    .or_default()
                    .push((template_id, *key));
            }
            if matches!(hole.sink, SinkClass::ComponentProperty { .. })
                && targets
                    .get_or_insert_with(|| render::hole_targets(&template.root))
                    .get(key)
                    .copied()
                    .unwrap_or_default()
                    .text_control(plan, hole)
            {
                restricted
                    .entry(hole.field)
                    .or_default()
                    .push((template_id, *key));
                if let Some(editor) = plan.text_editor(template_id, *key) {
                    edited.insert(hole.field);
                    let slot = (editor.input, editor.field);
                    if bindings
                        .insert(hole.field, slot)
                        .is_some_and(|other| other != slot)
                    {
                        conditional.insert(hole.field);
                    }
                }
            }
        }
    }
    let roots = (!conditional.is_empty()).then(|| row_templates(plan, id));
    let rows: Vec<Row> = output
        .rows
        .iter()
        .map(|row| {
            for clearance in [evaluator.session.clearance(), display] {
                if !labels
                    .can_access_id(clearance, &row.record.label)
                    .map_err(|_| Refusal::Refused)?
                {
                    return Err(crate::cfc::Cause::Clearance.refused());
                }
            }
            let selected = roots
                .as_deref()
                .map(|templates| selected_templates(plan, templates, row))
                .transpose()?;
            let mut fields = PlanTable::new();
            for (&id, datum) in row.fields()? {
                let ty = types.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?;
                // Withhold only the destination. The
                // link's children have independent display checks.
                let optional = || {
                    ty.optional || matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. })
                };
                if (*datum.value == Value::Undefined
                    && (display_only.contains(&FieldId(id))
                        || members.contains(&FieldId(id)) && !optional()))
                    || !crate::cfc::readable(datum, evaluator.session.clearance(), labels)
                        .map_err(|_| Refusal::Refused)?
                    || !crate::cfc::readable(datum, display, labels)
                        .map_err(|_| Refusal::Refused)?
                {
                    if !display_only.contains(&FieldId(id)) && !members.contains(&FieldId(id)) {
                        return Err(crate::cfc::Cause::Clearance.refused());
                    }
                    fields.insert(id, withheld());
                    continue;
                }
                let blank;
                // The arms of a conditional control share one column. The
                // renderer checks the value again for the arm that it mounts.
                let targets = restricted.get(&FieldId(id));
                let mut shown = targets.is_none();
                for &(template, hole) in targets.into_iter().flatten() {
                    if conditional.contains(&FieldId(id))
                        && selected
                            .as_ref()
                            .is_some_and(|active| !active.contains(&template))
                    {
                        continue;
                    }
                    let target = render::Target::default();
                    if target
                        .display(template, hole, datum, evaluator, display, labels)?
                        .is_some()
                    {
                        shown = true;
                        break;
                    }
                }
                let datum = if !shown {
                    let value = if ty.optional
                        || matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. })
                    {
                        Value::Undefined
                    } else if matches!(plan.types[ty.ty.0 as usize], TypeDef::Array { .. }) {
                        Value::Array(vec![])
                    } else {
                        Value::Text("".into())
                    };
                    // The column of an editor keeps its label. A session that
                    // may read public data only then gets the same answer with
                    // and without a stored text.
                    let mut label = labels.public();
                    if edited.contains(&FieldId(id)) {
                        label = wrapped_label(datum, labels)?;
                    }
                    blank = Datum::new(value, label);
                    &blank
                } else {
                    datum
                };
                // A present sparse record member becomes an explicit
                // optional when exported as a standalone column.
                let present;
                let datum = if matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. })
                    && !matches!(*datum.value, Value::Undefined | Value::Some(_))
                {
                    present = Datum::new(Value::Some(datum.clone()), datum.label.clone());
                    &present
                } else {
                    datum
                };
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
    let packed = Output {
        reason: None,
        support: Default::default(),
        existence: portable(labels, &existence)?,
        rows,
        members: Default::default(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let packed = {
        let mut packed = packed;
        member::project(evaluator, id, &output.rows, &mut packed, labels, display)?;
        packed
    };
    Ok(packed)
}

// Packed fields index row and field references at every nesting level.
// Walk breadth first so the shortest path determines each target's depth.
fn application_support(
    evaluator: &Evaluator,
    display: &Clearance,
    id: ViewId,
    rows: &[Row],
    labels: &mut LabelDictionary,
) -> Result<crate::runtime::RowTable<Row>, Refusal> {
    use commonfabric_core_oplib::collections::{MAX_DEPTH, MAX_ELEMENTS};
    use std::collections::VecDeque;

    let mut support = crate::runtime::RowTable::default();
    let captured = application_fields(evaluator.plan(), id);
    if captured.is_empty() {
        return Ok(support);
    }
    let mut pending = VecDeque::new();
    let mut seen = PlanKeys::new();
    // Each label accounts for one value node, including repeated links.
    let mut remaining = BUDGET;
    let mut enqueue = |field: &Field, depth: usize, pending: &mut VecDeque<_>| {
        remaining = remaining
            .checked_sub(field.labels.len() as u64)
            .ok_or(Refusal::Limit)?;
        for (id, &relation) in &field.references {
            let key = RowKey {
                relation,
                id: image::parse_id(id),
            };
            if seen.insert(key.clone()) {
                if depth > MAX_DEPTH || seen.len() > MAX_ELEMENTS {
                    return Err(Refusal::Limit);
                }
                pending.push_back((key, depth));
            }
        }
        Ok(())
    };
    for row in rows {
        for field in captured.iter().filter_map(|f| row.fields.get(&f.0)) {
            enqueue(field, 1, &mut pending)?;
        }
    }
    while let Some((key, depth)) = pending.pop_front() {
        let row = match support_row(evaluator, display, &key, labels, None) {
            Ok(row) => row,
            // An absent target and a denied target produce the same delivery.
            Err(Refusal::Refused) => continue,
            Err(error) => return Err(error),
        };
        for field in row.fields.values() {
            enqueue(field, depth + 1, &mut pending)?;
        }
        support.insert(key, row);
    }
    Ok(support)
}

/// Packs the requested columns of a delivered row in the session's partition.
/// Both session and display clearances must admit the entire selection.
pub fn pack_reference(
    evaluator: &Evaluator,
    display: &Clearance,
    key: &RowKey,
    labels: &mut LabelDictionary,
    selected: &PlanKeys<FieldUse>,
) -> Result<Row, Refusal> {
    support_row(evaluator, display, key, labels, Some(selected))
}

// The row belongs to everybody or to this session's own partition.
pub(super) fn support_row(
    evaluator: &Evaluator,
    display: &Clearance,
    key: &RowKey,
    labels: &mut LabelDictionary,
    selected: Option<&PlanKeys<FieldUse>>,
) -> Result<Row, Refusal> {
    let plan = evaluator.plan();
    if !evaluator.in_scope(key) {
        return Err(Refusal::Refused);
    }
    let clearances = [evaluator.session.clearance(), display];
    let base = crate::cfc::row_membership(evaluator.world, key, labels)?;
    for c in clearances {
        if !labels
            .can_access_id(c, &base)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
    }
    let target = evaluator
        .world
        .referenced(evaluator.session, key)
        .ok_or(Refusal::Refused)?;
    let existence = labels
        .join_ids(&base, &target.existence)
        .map_err(|_| Refusal::Refused)?;
    for c in clearances {
        if !labels
            .can_access_id(c, &existence)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
    }
    let mut fields = PlanTable::new();
    // Absence is observable and carries the same declared floor as a value.
    for (&field, column) in &plan.relations[&key.relation].fields {
        let address = FieldUse {
            relation: key.relation,
            field,
        };
        if selected.is_some_and(|s| !s.contains(&address)) {
            continue;
        }
        let ty = &column.ty;
        let loaded = !plan.interface.field_scopes.contains_key(&address)
            || evaluator.world.scoped_fields.contains(&address);
        let value = match crate::cfc::project_field(
            evaluator.world,
            (key.relation, field),
            ty,
            target.fields.get(&field),
            labels,
        ) {
            Ok(value) if loaded => {
                let mut admitted = true;
                for c in clearances {
                    admitted &=
                        crate::cfc::readable(&value, c, labels).map_err(|_| Refusal::Refused)?;
                }
                admitted.then_some(value)
            }
            Ok(_) | Err(Refusal::Refused) => None,
            Err(error) => return Err(error),
        };
        let value = match value {
            Some(value) if crate::cfc::lost(plan, address, Some(&value)) => {
                Datum::new(Value::Reason(UnavailableReason::Error), value.label)
            }
            Some(value) => value,
            None if selected.is_some() => return Err(Refusal::Refused),
            // Only what reads the field goes without it. Leaving the field out would
            // say that an optional value is absent.
            None => Datum::new(Value::Reason(UnavailableReason::Error), existence.clone()),
        };
        fields.insert(field.0, Field::pack(plan, ty, &value, labels)?);
    }
    Ok(Row {
        id: key.id,
        label: portable(labels, &existence)?,
        fields,
    })
}

// A reference in an event argument alone does not authorize materializing
// its target for a child. Follow only the columns read by application inputs.
fn application_fields(plan: &ExecutablePlan, id: ViewId) -> PlanSet<FieldId> {
    let mut fields = PlanSet::new();
    let mut pending = plan
        .templates
        .values()
        .filter(|t| t.view == id)
        .map(|t| &t.root)
        .collect::<Vec<_>>();
    while let Some(node) = pending.pop() {
        match node {
            TemplateNode::Application { sub_plan, bindings } => {
                let defaults = &plan.sub_plans[sub_plan].bindings;
                for binding in defaults
                    .iter()
                    .filter(|(k, _)| !bindings.contains_key(k))
                    .map(|(_, v)| v)
                    .chain(bindings.values())
                {
                    match binding {
                        Binding::Column { field } | Binding::FieldRef { row: field, .. } => {
                            fields.insert(*field);
                        }
                        Binding::Compute { function } => {
                            row_fields(plan, *function, &mut fields);
                        }
                        _ => {}
                    }
                }
            }
            TemplateNode::Fragment { children }
            | TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. } => pending.extend(children),
            _ => {}
        }
    }
    fields
}

/// Validate support separately from the projection. These rows may satisfy
/// captured references but must never extend a parent scan or handler image.
pub(super) fn restore_support(
    plan: &ExecutablePlan,
    image: &Image,
    sub: &Subscription,
    labels: &mut LabelDictionary,
) -> Result<crate::runtime::RowTable<crate::Row>, Refusal> {
    let mut rows = crate::runtime::RowTable::default();
    for (key, row) in image.values().flat_map(|o| &o.support) {
        rows.insert(key.clone(), restore_row(plan, key, row, sub, labels)?);
    }
    Ok(rows)
}

pub(super) fn restore_row(
    plan: &ExecutablePlan,
    key: &RowKey,
    row: &Row,
    sub: &Subscription,
    labels: &mut LabelDictionary,
) -> Result<crate::Row, Refusal> {
    let relation = plan.relations.get(&key.relation).ok_or(Refusal::Missing)?;
    let existence = labels
        .intern(row.label.clone())
        .map_err(|_| Refusal::Refused)?;
    let mut fields = PlanTable::new();
    for (&id, field) in &row.fields {
        let id = FieldId(id);
        let ty = &relation.fields.get(&id).ok_or(Refusal::Missing)?.ty;
        fields.insert(id, field.restore(plan, ty, labels)?);
    }
    for clearance in [sub.session.clearance(), &sub.display] {
        if !labels
            .can_access_id(clearance, &existence)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
        for value in fields.values() {
            if !crate::cfc::readable(value, clearance, labels).map_err(|_| Refusal::Refused)? {
                return Err(Refusal::Refused);
            }
        }
    }
    Ok(crate::Row { existence, fields })
}

pub fn restore(
    plan: &ExecutablePlan,
    image: &Image,
    labels: &mut LabelDictionary,
) -> Result<Delivered, Refusal> {
    restore_delta(plan, image, labels, None)
}

/// Carry the decoded records of untouched keys across window moves. Several
/// views can publish to one query slot, so only reuse unambiguous outputs.
pub(super) fn restore_delta(
    plan: &ExecutablePlan,
    image: &Image,
    labels: &mut LabelDictionary,
    previous: Option<(&Image, &Delivered, &Changes)>,
) -> Result<Delivered, Refusal> {
    let mut outputs = Delivered::new();
    let mut sources = PlanTable::new();
    if let Some((before, _, _)) = previous {
        for &(id, window) in before.keys() {
            let key = (plan.views[&id].query, window);
            if sources.insert(key, Some(id)).is_some() {
                sources.insert(key, None);
            }
        }
    }
    for (&(id, window), rows) in image {
        let types = columns(plan, id)?;
        let key = (plan.views[&id].query, window);
        let prior = previous.and_then(|(_, delivered, edits)| {
            if sources.get(&key) != Some(&Some(id)) {
                return None;
            }
            let prior = delivered.get(&key)?.as_ref().ok()?;
            let mut changed = Vec::new();
            if let Some(changes) = edits.get(&(id, window)) {
                for change in changes {
                    if let Edit::Update {
                        support: None, id, ..
                    }
                    | Edit::Remove(id) = change
                    {
                        changed.push((*id, ()));
                    }
                }
            }
            Some((prior, crate::table(changed)))
        });
        let mut positions = None;
        let existence = labels
            .intern(rows.existence.clone())
            .map_err(|_| Refusal::Refused)?;
        if let Some(reason) = rows.reason {
            let failure = Unavailable {
                label: existence,
                reason: reason.into(),
            };
            // Rows of another view of this query stay, as they do below.
            if !matches!(outputs.get(&key), Some(Ok(shown)) if !shown.rows.is_empty()) {
                outputs.insert(key, Err(failure));
            }
            continue;
        }
        let mut output = QueryOutput {
            rows: Vec::new(),
            existence,
            cursors: Default::default(),
        };
        for (i, row) in rows.rows.iter().enumerate() {
            if let Some((old, changed)) = &prior
                && !changed.contains_key(&row.id)
                && let Some(index) =
                    crate::previous_position(&old.rows, &mut positions, i, row.id, |r| r.id)
            {
                let mut retained = old.rows[index].clone();
                if index != i {
                    retained.order = Rc::new(QueryOrder::Ordinal(i as u64));
                }
                output.rows.push(retained);
                continue;
            }
            let mut fields = PlanTable::new();
            for (&key, field) in &row.fields {
                let ty = types.get(&FieldId(key)).ok_or(Refusal::InvalidInput)?;
                // Only the server may supply a display encoding, and only for a
                // column that a link, a title or a part shows.
                if let Some(Stored::Opaque(bytes)) = &field.value
                    && display_column(plan, id, key)
                {
                    let [label] = field.labels.as_slice() else {
                        return Err(Refusal::InvalidInput);
                    };
                    let shown = if bytes.is_empty() {
                        Value::Undefined
                    } else {
                        Value::Opaque(Bytes(bytes.clone()))
                    };
                    fields.insert(
                        key,
                        Datum::new(
                            shown,
                            labels.intern(label.clone()).map_err(|_| Refusal::Refused)?,
                        ),
                    );
                    continue;
                }
                let mut value = field.restore(plan, ty, labels)?;
                if field.wrapped
                    && let Value::Some(inner) = &*value.value
                {
                    let label = crate::cfc::observe(labels, &inner.label, &value.label)?;
                    value = Datum::new((*inner.value).clone(), label);
                }
                fields.insert(key, value);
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
        if !output.rows.is_empty() || !outputs.contains_key(&key) {
            outputs.insert(key, Ok(output));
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
    check_output(evaluator, request, display, image, labels, false).map(drop)
}

/// Checks a directory window whose member handles are consumed by the
/// composition resolver, independently of the rendered child sinks.
pub fn check_window(
    evaluator: Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &Image,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    check_output(evaluator, request, display, image, labels, true).map(drop)
}

/// Reuse the checked scene for capture selection when it contains the
/// complete owner records. Member handles can be omitted by the sink check
/// and must then be recovered from the original projection.
#[cfg(not(target_arch = "wasm32"))]
pub fn checked_owners(
    evaluator: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &Image,
    labels: &mut LabelDictionary,
) -> Result<Vec<projected::Owner>, Refusal> {
    let plan = evaluator.plan();
    let scene = check_output(
        Evaluator { ..*evaluator },
        request,
        display.clone(),
        image,
        labels,
        true,
    )?;
    if plan
        .templates
        .values()
        .all(|t| projected::sites(&t.root).is_empty())
    {
        return Ok(Vec::new());
    }
    if !image.contains_key(&(request.view, 0))
        || plan
            .templates
            .values()
            .any(|t| projected::member_holes(t).next().is_some())
    {
        return projected::owners(evaluator, request, display, image, labels);
    }
    projected::scene_owners(plan, scene)
}

fn check_output(
    evaluator: Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &Image,
    labels: &mut LabelDictionary,
    directory: bool,
) -> Result<render::Scene, Refusal> {
    let plan = evaluator.plan();
    let mut delivered = restore(plan, image, labels)?;
    // A member reference selects an installed provider. It has already
    // passed both read checks in pack. Exclude it from the display projection
    // only when no template can also write the column to a DOM destination.
    if directory {
        for template in plan.templates.values() {
            for site in projected::sites(&template.root) {
                let TemplateNode::MemberView { member, .. } = site else {
                    continue;
                };
                let field = template.holes[member].field;
                let query = plan.views[&template.view].query;
                if render::hole_targets(&template.root).contains_key(member)
                    || plan
                        .templates
                        .values()
                        .filter(|t| plan.views[&t.view].query == query)
                        .flat_map(|t| t.holes.values())
                        .filter(|h| h.field == field)
                        .count()
                        != 1
                {
                    continue;
                }
                for ((q, _), output) in delivered.iter_mut() {
                    if *q == query {
                        for row in output.iter_mut().flat_map(|o| &mut o.rows) {
                            if let Value::Record(fields) = Rc::make_mut(&mut row.record.value) {
                                fields.remove(&field.0);
                            }
                        }
                    }
                }
            }
        }
    }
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
        delivered: Some((&delivered, &sub.parameters)),
        ..evaluator
    };
    crate::subs::checked_scene(&evaluator, &sub, labels, BUDGET)
}

/// Visits only lists in the selected region arms, using the renderer's own
/// selector and traversal rules. Region templates inherit their owning row.
pub fn walk(
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    mut read: impl FnMut(ViewId, Option<&Window>) -> Result<Outcome<Vec<OutputRow>>, Refusal>,
) -> Result<(), Refusal> {
    // Without its own row a page has no place for a reason.
    let root = read(request.view, None)?.map_err(|_| Refusal::Refused)?;
    render::scene(
        plan,
        request.plan,
        request.view,
        &root,
        None,
        &mut read,
        &mut |template, hole, _, v| {
            // Walking selects regions and lists only. A wrapped member is
            // resolved separately against its provider, never as a selector.
            if matches!(*v.value, Value::Some(_))
                && projected::sites(&plan.templates[&template].root)
                    .iter()
                    .any(|n| matches!(n,TemplateNode::MemberView{member,..} if *member==hole))
            {
                return Ok(None);
            }
            Ok(Some(v.clone()))
        },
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
        let before_output = old.get(&id);
        let after_output = next.get(&id);
        let members = diff_support(
            before_output.map(|o| &o.members),
            after_output.map(|o| &o.members),
        );
        if !members.is_empty() {
            result.insert((id.0, id.1 | MEMBER), members);
        }
        let mut edits = diff_support(
            before_output.map(|o| &o.support),
            after_output.map(|o| &o.support),
        );
        let existence = next
            .get(&id)
            .map(|o| o.existence.clone())
            .unwrap_or_default();
        if old.get(&id).is_none_or(|o| o.existence != existence) {
            edits.push(Edit::Existence(existence));
        }
        let reason = after_output.and_then(|o| o.reason);
        if before_output.and_then(|o| o.reason) != reason {
            edits.push(Edit::Reason(reason));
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
                    support: None,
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

fn diff_support(
    before: Option<&crate::runtime::RowTable<Row>>,
    after: Option<&crate::runtime::RowTable<Row>>,
) -> Vec<Edit> {
    let empty = crate::runtime::RowTable::default();
    let prior = before.unwrap_or(&empty);
    let current = after.unwrap_or(&empty);
    let mut edits = Vec::new();
    for (key, row) in current {
        if prior.get(key) != Some(row) {
            edits.push(Edit::Update {
                support: Some(key.relation),
                id: key.id,
                label: Some(row.label.clone()),
                fields: row
                    .fields
                    .iter()
                    .map(|(&f, v)| (f, Some(v.clone())))
                    .collect(),
            });
        }
    }
    for key in prior.keys().filter(|k| !current.contains_key(k)) {
        edits.push(Edit::Update {
            support: Some(key.relation),
            id: key.id,
            label: None,
            fields: Default::default(),
        });
    }
    edits
}

// Window ordinals are bounded by the template table. The high bit selects
// support owned by the provider rather than a relation in the parent plan.
const MEMBER: u32 = 1 << 31;

pub(super) fn apply(image: &mut Image, changes: &Changes) -> Result<(), Refusal> {
    for (&view, edits) in changes {
        let output = image.entry((view.0, view.1 & !MEMBER)).or_default();
        let support_rows = if view.1 & MEMBER == 0 {
            &mut output.support
        } else {
            if edits.iter().any(|edit| {
                !matches!(
                    edit,
                    Edit::Update {
                        support: Some(_),
                        ..
                    }
                )
            }) {
                return Err(Refusal::InvalidInput);
            }
            &mut output.members
        };
        let rows = &mut output.rows;
        let mut order = crate::map_vec(&*rows, |r| r.id);
        // Track positions independently of the payloads so taking a row
        // leaves a reusable slot and never shifts other rows.
        let mut positions = crate::positions(rows.len());
        let mut by_id = Vec::with_capacity(rows.len());
        for row in rows.drain(..) {
            let i = crate::position(&mut positions, row.id, by_id.len());
            if i == by_id.len() {
                by_id.push(None);
            }
            by_id[i] = Some(row);
        }
        // The order is independent of the identity map.
        for edit in edits {
            match edit {
                Edit::Existence(label) => output.existence = label.clone(),
                Edit::Reason(reason) => output.reason = *reason,
                Edit::Remove(id) => {
                    positions
                        .get(id)
                        .map(|&i| &mut by_id[i])
                        .and_then(Option::take)
                        .ok_or(Refusal::InvalidInput)?;
                    order.retain(|x| x != id);
                }
                Edit::Place { id, at } => {
                    if positions.get(id).is_some_and(|&i| by_id[i].is_some()) {
                        order.retain(|x| x != id);
                    }
                    if *at as usize > order.len() || order.len() >= MAX_ROWS {
                        return Err(Refusal::InvalidInput);
                    }
                    order.insert(*at as usize, *id);
                }
                Edit::Update {
                    support: Some(relation),
                    id,
                    label,
                    fields,
                } => {
                    let key = crate::RowKey {
                        relation: *relation,
                        id: *id,
                    };
                    if let Some(label) = label {
                        let mut values = PlanTable::new();
                        for (&key, value) in fields {
                            values.insert(key, value.clone().ok_or(Refusal::InvalidInput)?);
                        }
                        support_rows.insert(
                            key,
                            Row {
                                id: *id,
                                label: label.clone(),
                                fields: values,
                            },
                        );
                    } else if !fields.is_empty() || support_rows.remove(&key).is_none() {
                        return Err(Refusal::InvalidInput);
                    }
                }
                Edit::Update {
                    support: None,
                    id,
                    label,
                    fields,
                } => {
                    let i = crate::position(&mut positions, *id, by_id.len());
                    if i == by_id.len() {
                        by_id.push(None);
                    }
                    let slot = &mut by_id[i];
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
                positions
                    .get(&key)
                    .map(|&i| &mut by_id[i])
                    .and_then(Option::take)
                    .ok_or(Refusal::InvalidInput)?,
            );
        }
        if by_id.iter().any(Option::is_some) {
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
    controller_views(plan, root, remote, None)
}

/// An unbound collection is always evaluated by the server, even while
/// its complete rows replace the window. Keep sending its controls so a
/// withdrawal can resume at the same tab selection.
pub fn browser_controllers(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    root: ViewId,
    remote: impl Iterator<Item = ViewId>,
) -> PlanKeys<ViewId> {
    controller_views(plan, root, remote, Some(policy))
}

/// A mounted view of an unbound list has a window, even when no rows
/// are visible, unless the server replaced it with the complete inputs.
/// A row supplied to resolve a reference says nothing about its siblings.
pub(super) fn held_lists(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    root: ViewId,
    image: &Image,
) -> Rc<PlanKeys<RelationId>> {
    let mut held = PlanKeys::new();
    // A finished root can come with just the windows that were drawn.
    // A missing list under a region or another list could be unopened.
    let mounted = if let Some(output) = image.get(&(root, 0)) {
        plan.views[&root]
            .template
            .into_iter()
            .filter(|_| !output.rows.is_empty())
            .flat_map(|id| regions_and_lists(&plan.templates[&id].root))
            .filter_map(|node| match node {
                TemplateNode::List { view, .. } => Some(*view),
                _ => None,
            })
            .collect()
    } else {
        browser_controllers(plan, policy, root, std::iter::empty())
    };
    for view in mounted {
        if image.range((view, 0)..=(view, u32::MAX)).next().is_some() {
            continue;
        }
        for input in &plan.views[&view].inputs {
            if let ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } = input
                && !policy.inputs.values().any(|f| f.relation == *relation)
                && plan.relations[relation].scope == Scope::PerSpace
                && plan.relations[relation].source == RelationSource::Stored
            {
                held.insert(*relation);
            }
        }
    }
    Rc::new(held)
}

fn controller_views(
    plan: &ExecutablePlan,
    root: ViewId,
    remote: impl Iterator<Item = ViewId>,
    browser: Option<&BrowserPolicy>,
) -> PlanKeys<ViewId> {
    let mut result = remote.collect::<PlanKeys<_>>();
    if result.is_empty() && browser.is_none() {
        return result;
    }
    let mut parents = PlanKeys::new();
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
        if browser.is_some_and(|policy| {
            plan.views[&owner].inputs.iter().any(|input| {
                matches!(input, ViewInput::Relation { relation } | ViewInput::NextExpiry { relation }
                    if !policy.inputs.values().any(|f| f.relation == *relation))
            })
        }) {
            result.insert(owner);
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
                        parents.insert(owner);
                    }
                    templates.push((*view, *item, false));
                }
                _ => {}
            }
        }
    }
    if !result.is_empty() {
        result.extend(parents);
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
                        && !plan.relations[&field.relation].presence()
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

/// A guarded copy has exactly one arm yielding a captured input and one
/// yielding absence. Leave the guard and its presence label server-owned.
fn guarded_copy(body: &Block, slot: ValueId) -> Option<ValueId> {
    fn yielded(arm: &Arm) -> Option<&Operation> {
        let Exit::Yield { value: Some(slot) } = arm.body.exit else {
            return None;
        };
        producer(&arm.body, slot).map(|(_, op)| op)
    }
    let (_, Operation::If { yes, no, .. }) = producer(body, slot)? else {
        return None;
    };
    for (present, absent) in [(yes, no), (no, yes)] {
        if let Operation::OptionalSome { value } = yielded(present)?
            && matches!(yielded(absent)?, Operation::OptionalNone)
        {
            return present.arguments.get(value.0 as usize).copied();
        }
    }
    None
}

/// Maps a block-local slot to its instruction position and operation.
/// Only instructions with a result allocate a slot after the parameters.
pub(super) fn producer(body: &Block, slot: ValueId) -> Option<(usize, &Operation)> {
    let index = (slot.0 as usize).checked_sub(body.parameters.len())?;
    body.instructions
        .iter()
        .enumerate()
        .filter(|(_, i)| i.result.is_some())
        .nth(index)
        .map(|(at, i)| (at, &i.operation))
}

/// Recognizes a singleton array constructed immediately before the exit.
pub(super) fn single_record(body: &Block, slot: ValueId) -> Option<ValueId> {
    let (at, Operation::ArrayNew { elements }) = producer(body, slot)? else {
        return None;
    };
    // Verified SSA excludes forward uses. A final allocation leaves no
    // instruction that could read, alias, or mutate the returned array.
    if at + 1 != body.instructions.len() {
        return None;
    }
    let [record] = elements.as_slice() else {
        return None;
    };
    Some(*record)
}

// Arm parameters can forward an input that the selected branch never reads.
// Only suppress a view refresh if no other operation consumes the draft.
pub(crate) fn unused_outside_copy(body: &Block, input: ValueId, copy: Option<ValueId>) -> bool {
    use Operation::*;
    for (i, instruction) in body.instructions.iter().enumerate() {
        let here = ValueId((body.parameters.len() + i) as u32);
        let unused = match &instruction.operation {
            Constant { .. } | OptionalNone | Null => true,
            Not { value }
            | OptionalSome { value }
            | OptionalIsSome { value }
            | OptionalGet { value }
            | Convert { value, .. }
            | LabelMeets { value, .. } => *value != input,
            RowGet { row, .. } | RowResolve { row, .. } => *row != input,
            RecordGet { record, .. } => *record != input,
            NumberArithmetic { left, right, .. }
            | NumberCompare { left, right, .. }
            | IntCompare { left, right, .. }
            | BoolEq { left, right }
            | EnumEq { left, right }
            | RefEq { left, right } => *left != input && *right != input,
            RequireIntegrity { value, meets } => *value != input && *meets != input,
            ArrayLen { array } => *array != input,
            ArrayGet { array, index, .. } => *array != input && *index != input,
            ArrayNew { elements } => !elements.contains(&input),
            RecordNew { fields } => fields.iter().all(|f| f.value != input),
            Call { arguments, .. } | Library { arguments, .. } => !arguments.contains(&input),
            If { condition, yes, no } => {
                *condition != input
                    && [yes, no].iter().all(|arm| {
                        if copy == Some(here) && arm.body.instructions.len() == 1 {
                            return true;
                        }
                        arm.arguments.iter().enumerate().all(|(j, arg)| {
                            *arg != input || unused_outside_copy(&arm.body, ValueId(j as u32), None)
                        })
                    })
            }
            _ => false,
        };
        if !unused {
            return false;
        }
    }
    match &body.exit {
        Exit::Yield { value } | Exit::Return { value } => *value != Some(input),
        Exit::Branch { target } => !target.arguments.contains(&input),
        Exit::BranchIf { condition, yes, no } => {
            *condition != input && !yes.arguments.contains(&input) && !no.arguments.contains(&input)
        }
        Exit::Fault { reason } => *reason != input,
        Exit::InvalidValue => true,
    }
}

// An editor whose guarded value is copied from a session column already
// owns that draft. Sending each keystroke back as a view control would
// replace the authenticated stored value with an unlabeled wire value.
pub(super) fn guarded_editor(
    evaluator: &Evaluator,
    policy: &BrowserPolicy,
    field: &FieldUse,
    labels: &mut LabelDictionary,
) -> bool {
    let plan = evaluator.plan();
    let mut found = false;
    for view in plan.views.values() {
        let query = &plan.queries[&view.query];
        for parameter in &query.parameters {
            let ParameterSource::Input { input } = parameter.source else {
                continue;
            };
            if policy.inputs.get(&input) != Some(field) {
                continue;
            }
            let Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } = &query.nodes[query.output.node.0 as usize].operator
            else {
                return false;
            };
            let Some(at) = arguments
                .iter()
                .position(|a| matches!(a,QueryArgument::Parameter{id} if *id==parameter.id))
            else {
                return false;
            };
            let slot = ValueId((sources.len() + at) as u32);
            let body = &plan.functions[function.0 as usize].body;
            let Exit::Return { value: Some(root) } = body.exit else {
                return false;
            };
            let Some(record) = single_record(body, root) else {
                return false;
            };
            let Some(Operation::RecordNew { fields }) = (record.0 as usize)
                .checked_sub(body.parameters.len())
                .and_then(|i| body.instructions.get(i))
                .map(|i| &i.operation)
            else {
                return false;
            };
            let Some(copy) = fields
                .iter()
                .find(|f| guarded_copy(body, f.value) == Some(slot))
            else {
                return false;
            };
            let uses = |arg: &QueryArgument| matches!(arg,QueryArgument::Parameter{id} if *id==parameter.id);
            if arguments.iter().filter(|a| uses(a)).count() != 1
                || !unused_outside_copy(body, slot, Some(copy.value))
                || query
                    .nodes
                    .iter()
                    .take(query.output.node.0 as usize)
                    .any(|node| match &node.operator {
                        Operator::Scan { .. }
                        | Operator::Map { .. }
                        | Operator::Join { .. }
                        | Operator::Group { .. }
                        | Operator::Sort { .. }
                        | Operator::Filter { .. } => false,
                        Operator::Project { arguments, .. }
                        | Operator::ApplyWithArguments { arguments, .. } => {
                            arguments.iter().any(uses)
                        }
                        Operator::Window { spec, .. } => {
                            uses(&spec.count) || spec.offset.as_ref().is_some_and(uses)
                        }
                        _ => true,
                    })
            {
                return false;
            }
            let Ok(value) = evaluator.input(input, labels) else {
                return false;
            };
            if !plan.templates.iter().any(|(&template_id, t)| {
                plan.views[&t.view].query == view.query
                    && t.holes.iter().any(|(&id, hole)| {
                        hole.field.0 == copy.field
                            && plan.text_editor(template_id, id).is_some_and(|editor| {
                                render::bound_text(editor, evaluator, &value, labels)
                            })
                    })
            }) {
                return false;
            }
            found = true;
        }
    }
    found
}

/// A bound singleton is available for local reads. A delivered window
/// does not establish that the browser holds an entire stored relation.
fn local_inputs(plan: &ExecutablePlan, policy: &BrowserPolicy, query: &QueryDef) -> bool {
    // A delivered query can also read a call whose state only the server
    // knows. The query does not list that relation among its inputs.
    if !plan.rules.is_empty()
        && plan
            .reachable(query.dependencies(plan).functions)
            .is_none_or(|functions| {
                functions.iter().any(|id| {
                    plan.functions[id.0 as usize]
                        .body
                        .contains_op(|op| matches!(op, Operation::Issue { .. }))
                })
            })
    {
        return false;
    }
    query.inputs.iter().all(|input| match input {
        ViewInput::Relation { relation } => plan.relations[relation].scope == Scope::PerSession,
        ViewInput::Binding { input } => policy.inputs.contains_key(input),
        ViewInput::Viewer
        | ViewInput::PolicyPosition
        | ViewInput::GrantPosition
        | ViewInput::CurrentDate
        | ViewInput::TimeBucket { .. } => true,
        _ => false,
    })
}

/// A local publication must leave the control that clears it usable.
pub(super) fn needs_empty_room(
    plan: &ExecutablePlan,
    snapshot: &Snapshot,
    field: &FieldUse,
) -> bool {
    snapshot.delivered.keys().any(|(id, _)| {
        let query = &plan.queries[id];
        !local_inputs(plan, &snapshot.policy, query) && query.presence_fields(plan).contains(field)
    })
}

/// Keep the checked projection of a query that reads a room or a list of the
/// tab only where a local query lacks inputs. Its room observations must still
/// match at the time of painting.
pub(super) fn projected_rooms(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    outputs: &mut Delivered,
) -> PlanTable<QueryId, PlanKeys<FieldUse>> {
    let mut guarded = PlanTable::new();
    outputs.retain(|(id, _), _| {
        let query = &plan.queries[id];
        let fields = query.presence_fields(plan);
        if fields.is_empty() && !tab_lists::reads_list(plan, policy, query) {
            return true;
        }
        if local_inputs(plan, policy, query) {
            return false;
        }
        if !fields.is_empty() {
            guarded.insert(*id, fields);
        }
        true
    });
    guarded
}

/// A projection can copy a session input directly into both a hole and a
/// captured event argument. Keep those copies in sync between keystrokes
/// and the next confirmed window. Computed values remain server-owned.
pub(super) fn overlay(
    evaluator: &Evaluator,
    policy: &BrowserPolicy,
    request: &BrowserSubscription,
    local: &[SessionOverlay],
    outputs: &mut Delivered,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let plan = evaluator.plan();
    // A server-only handler can update a captured argument even when the
    // browser cannot replay its writes. A synthesized default is not a draft.
    let edited: PlanSet<_> = local
        .iter()
        .filter(|state| state.belongs(&request.space, &request.instance, plan.header.lineage))
        .flat_map(|state| &state.edits)
        .filter_map(|edit| match &edit.change {
            RowChange::Set(key, field, _) => Some((key.relation, *field)),
            _ => None,
        })
        .collect();
    if edited.is_empty() {
        return Ok(());
    }
    for ((id, _), output) in outputs.iter_mut() {
        let query = &plan.queries[id];
        let (function, arguments, sources, array) =
            match &query.nodes[query.output.node.0 as usize].operator {
                Operator::Project {
                    function,
                    arguments,
                    sources,
                    filter: false,
                    ..
                } => (function, arguments, sources, false),
                Operator::ApplyWithArguments {
                    function,
                    arguments,
                    sources,
                    ..
                } => (function, arguments, sources, true),
                _ => continue,
            };
        let body = &plan.functions[function.0 as usize].body;
        let Exit::Return {
            value: Some(mut root),
        } = body.exit
        else {
            continue;
        };
        if array {
            let Some(record) = single_record(body, root) else {
                continue;
            };
            root = record;
        }
        let shared =
            QueryArgument::shared_function(arguments).map(|id| &plan.functions[id.0 as usize].body);
        let mut drafts = Drafts {
            plan,
            copies: PlanMap::new(),
            shared: PlanMap::new(),
        };
        for (i, arg) in arguments.iter().enumerate() {
            if let QueryArgument::Shared { field, .. } = arg
                && let Some(body) = shared
                && let Exit::Return { value: Some(root) } = body.exit
                && let Some((_, Operation::RecordNew { fields })) = producer(body, root)
                && let Some(entry) = fields.iter().find(|entry| entry.field == *field)
            {
                let slot = ValueId((sources.len() + i) as u32);
                drafts.shared.insert(slot, (body, entry.value));
            }
            if let QueryArgument::Parameter { id } = arg
                && let Some(Parameter {
                    source: ParameterSource::Input { input },
                    ..
                }) = query.parameters.iter().find(|p| p.id == *id)
                && let Some(field) = policy.inputs.get(input)
                && plan.relations[&field.relation].scope == Scope::PerSession
                && edited.contains(&(field.relation, field.field))
            {
                drafts.copies.insert(
                    ValueId((sources.len() + i) as u32),
                    evaluator.input(*input, labels)?,
                );
            }
        }
        if !drafts.copies.is_empty() {
            let regions = regions_of(plan, *id);
            let missing = if regions.is_empty() {
                PlanSet::new()
            } else {
                drafts.computed(body, root)
            };
            for row in output.iter_mut().flat_map(|o| &mut o.rows) {
                let delivered = (!missing.is_empty()).then(|| row.record.clone());
                replace(&drafts, body, root, &mut row.record, labels)?;
                if let Some(delivered) = delivered {
                    keep_regions(plan, &regions, &missing, &delivered, &mut row.record);
                }
            }
        }
    }
    Ok(())
}

/// The regions in the templates that draw the rows of one query.
fn regions_of(plan: &ExecutablePlan, query: QueryId) -> Vec<(FieldId, &TemplateNode)> {
    let drawn = |t: &&PlanTemplate| plan.views[&t.view].query == query;
    let templates = plan.templates.values().filter(drawn);
    templates
        .flat_map(|t| regions_and_lists(&t.root).map(move |node| (t, node)))
        .filter_map(|(t, node)| match node {
            TemplateNode::Region { selector, .. } => Some((t.holes[selector].field, node)),
            _ => None,
        })
        .collect()
}

/// The server computes only the arm that it selects, and the columns of the
/// other arm hold blank values. A region keeps its delivered arm until the
/// server has computed what the arm of the tab's own value needs.
fn keep_regions(
    plan: &ExecutablePlan,
    regions: &[(FieldId, &TemplateNode)],
    missing: &PlanSet<FieldId>,
    delivered: &Datum,
    shown: &mut Datum,
) {
    let (Value::Record(before), Value::Record(after)) =
        (&*delivered.value, Rc::make_mut(&mut shown.value))
    else {
        return;
    };
    let mut kept = Vec::new();
    for &(field, region) in regions {
        let old = before.get(&field.0);
        let arm = selected_arm(region, after.get(&field.0));
        if arm != selected_arm(region, old)
            && arm.is_some_and(|arm| needs_any(plan, arm, missing, after))
            && let Some(old) = old
        {
            kept.push((field.0, old.clone()));
        }
    }
    for (field, old) in kept {
        after.insert(field, old);
    }
}

fn selected_arm(region: &TemplateNode, value: Option<&Datum>) -> Option<TemplateId> {
    let TemplateNode::Region { arms, default, .. } = region else {
        return None;
    };
    value.map_or(*default, |value| render::selected(value, arms, *default))
}

/// Whether a template, with the arms that its regions select, uses one of
/// `columns`.
fn needs_any(
    plan: &ExecutablePlan,
    template: TemplateId,
    columns: &PlanSet<FieldId>,
    values: &PlanTable<u32, Datum>,
) -> bool {
    let mut pending = vec![template];
    let mut seen = PlanSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let template = &plan.templates[&id];
        if template.holes.values().any(|h| columns.contains(&h.field))
            || captured_fields(plan, &template.root)
                .iter()
                .any(|field| columns.contains(field))
        {
            return true;
        }
        for node in regions_and_lists(&template.root) {
            if let TemplateNode::Region { selector, .. } = node {
                let field = template.holes[selector].field;
                pending.extend(selected_arm(node, values.get(&field.0)));
            }
        }
    }
    false
}

/// The columns that the events and the nested patterns of a template take.
fn captured_fields(plan: &ExecutablePlan, root: &TemplateNode) -> PlanSet<FieldId> {
    fn bound(plan: &ExecutablePlan, binding: &Binding, fields: &mut PlanSet<FieldId>) {
        match binding {
            Binding::Column { field } | Binding::FieldRef { row: field, .. } => {
                fields.insert(*field);
            }
            Binding::Compute { function } => row_fields(plan, *function, fields),
            Binding::Query { captured, .. }
            | Binding::Verb {
                state: captured, ..
            } => captured.values().for_each(|b| bound(plan, b, fields)),
            _ => {}
        }
    }
    let mut fields = PlanSet::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let events = match node {
            TemplateNode::Element {
                events, children, ..
            }
            | TemplateNode::Component {
                events, children, ..
            } => {
                pending.extend(children);
                events
            }
            TemplateNode::Guest { events, .. } => events,
            TemplateNode::Fragment { children } => {
                pending.extend(children);
                continue;
            }
            TemplateNode::Application { sub_plan, bindings } => {
                let defaults = &plan.sub_plans[sub_plan].bindings;
                for binding in defaults
                    .iter()
                    .filter(|(k, _)| !bindings.contains_key(k))
                    .map(|(_, v)| v)
                    .chain(bindings.values())
                {
                    bound(plan, binding, &mut fields);
                }
                continue;
            }
            _ => continue,
        };
        for event in events.values() {
            if let EventBindingTarget::VerbRef { reference }
            | EventBindingTarget::FieldRef { reference } = &event.target
            {
                bound(plan, reference, &mut fields);
            }
            let lookups = event.lookups.iter().flat_map(|l| l.parameters.values());
            for argument in event.arguments.values().chain(lookups) {
                match argument {
                    EventArgument::Column { field }
                    | EventArgument::GuestRow {
                        collection: field, ..
                    } => {
                        fields.insert(*field);
                    }
                    EventArgument::Compute { function } => {
                        row_fields(plan, *function, &mut fields);
                    }
                    _ => {}
                }
            }
        }
    }
    fields
}

/// Adds the columns that a function reads from the row that it gets first.
fn row_fields(plan: &ExecutablePlan, function: FunctionId, fields: &mut PlanSet<FieldId>) {
    for instruction in &plan.functions[function.0 as usize].body.instructions {
        if let Operation::RowGet {
            row: ValueId(0),
            field,
        } = instruction.operation
        {
            fields.insert(field);
        }
    }
}

/// The session inputs a projection copies, by the parameter that holds each.
struct Drafts<'a> {
    plan: &'a ExecutablePlan,
    copies: PlanMap<ValueId, Datum>,
    /// Where another function made each value that the rows share. Its
    /// parameters are the leading parameters of the row's function.
    shared: PlanMap<ValueId, (&'a Block, ValueId)>,
}

impl Drafts<'_> {
    /// The columns of a projection that it computes from the tab's own values,
    /// and does not merely copy.
    fn computed(&self, body: &Block, root: ValueId) -> PlanSet<FieldId> {
        let Some((_, Operation::RecordNew { fields })) = producer(body, root) else {
            return PlanSet::new();
        };
        let copies = self.copies.keys().copied().collect::<PlanSet<_>>();
        let mut given = copies.clone();
        if let Some(&(shared, _)) = self.shared.values().next() {
            let used = dependents(shared, copies.clone());
            let uses = self.shared.iter().filter(|(_, (_, v))| used.contains(v));
            given.extend(uses.map(|(&slot, _)| slot));
        }
        let used = dependents(body, given);
        let copied = |slot: ValueId| {
            let made = self.shared.get(&slot).map(|&(_, value)| value);
            copies.contains(&made.unwrap_or(slot))
        };
        fields
            .iter()
            .filter(|entry| used.contains(&entry.value) && !copied(entry.value))
            .map(|entry| FieldId(entry.field))
            .collect()
    }
}

/// Adds to `slots` every value of a block that one of them can decide.
fn dependents(body: &Block, mut slots: PlanSet<ValueId>) -> PlanSet<ValueId> {
    let mut next = body.parameters.len() as u32;
    let mut locals = PlanSet::new();
    for instruction in &body.instructions {
        let operation = &instruction.operation;
        let mut used = reads_any(operation, &locals);
        (operation.clone()).visit_operands(|slot| used |= slots.contains(slot));
        if used {
            locals.extend(operation.assigned_locals());
            if let Operation::LocalSet { local, .. } = operation {
                locals.insert(*local);
            }
        }
        if instruction.result.is_some() {
            if used {
                slots.insert(ValueId(next));
            }
            next += 1;
        }
    }
    slots
}

/// Whether an operation, or a block inside it, reads one of `locals`.
fn reads_any(operation: &Operation, locals: &PlanSet<LocalId>) -> bool {
    let mut pending = Vec::new();
    operation.push_blocks(&mut pending);
    let read = |o: &Operation| matches!(o, Operation::LocalGet { local } if locals.contains(local));
    if read(operation) {
        return true;
    }
    while let Some(block) = pending.pop() {
        for instruction in &block.instructions {
            if read(&instruction.operation) {
                return true;
            }
            instruction.operation.push_blocks(&mut pending);
        }
    }
    false
}

fn replace(
    drafts: &Drafts<'_>,
    body: &Block,
    slot: ValueId,
    datum: &mut Datum,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let Drafts { plan, copies, .. } = drafts;
    if let Some(copy) = guarded_copy(body, slot)
        && copies.contains_key(&copy)
    {
        if *datum.value == Value::Undefined {
            return Ok(());
        }
        let value = if let Value::Some(inner) = Rc::make_mut(&mut datum.value) {
            inner
        } else {
            datum
        };
        return replace(drafts, body, copy, value, labels);
    }
    if let Some(input) = copies.get(&slot) {
        let label = labels
            .join_ids(&input.label, &datum.label)
            .map_err(|_| Refusal::Refused)?;
        *datum = Datum::new((*input.value).clone(), label);
        return Ok(());
    }
    let Some((at, operation)) = producer(body, slot) else {
        return match drafts.shared.get(&slot) {
            Some(&(body, slot)) => replace(drafts, body, slot, datum, labels),
            None => Ok(()),
        };
    };
    // A field of a record that the rows share. The compiler makes such a record
    // for the values that exceed the parameters of a row's function.
    if let Operation::RecordGet { record, field } = operation
        && producer(body, *record).is_none()
        && let Some(&(body, record)) = drafts.shared.get(record)
        && let Some((_, Operation::RecordNew { fields })) = producer(body, record)
        && let Some(entry) = fields.iter().find(|entry| entry.field == *field)
    {
        return replace(drafts, body, entry.value, datum, labels);
    }
    match (operation, Rc::make_mut(&mut datum.value)) {
        (Operation::RecordGet { record, field }, Value::Array(items)) if !items.is_empty() => {
            // A conditional region can capture an array of records in a
            // button argument. Only the nonempty arm can have supplied
            // these items. Leave the guard and all computed values intact.
            if let Some((arm, slot)) = captured_array(&plan.constants, body, *record, *field) {
                let local = Drafts {
                    plan,
                    copies: arm
                        .arguments
                        .iter()
                        .enumerate()
                        .filter_map(|(i, id)| Some((ValueId(i as u32), copies.get(id)?.clone())))
                        .collect(),
                    shared: PlanMap::new(),
                };
                replace(&local, &arm.body, slot, datum, labels)?;
            }
        }
        (Operation::RecordNew { fields }, Value::Record(record)) => {
            let ty = body.instructions[at].result;
            let types = match ty.and_then(|ty| plan.types.get(ty.0 as usize)) {
                Some(TypeDef::Record { fields }) => Some(fields),
                _ => None,
            };
            for entry in fields {
                let Some(child) = record.get_mut(&entry.field) else {
                    continue;
                };
                replace(drafts, body, entry.value, child, labels)?;
                // An optional input holds its value as `Some`, and an optional
                // field of a record holds the value itself.
                if let Some(ty) = types.and_then(|types| types.get(&entry.field))
                    && let Some(value) = crate::eval::types::present(plan, ty, child, labels)?
                {
                    *child = value;
                }
            }
        }
        (Operation::ArrayNew { elements }, Value::Array(items))
            if items.len() == elements.len() =>
        {
            for (&slot, child) in elements.iter().zip(items) {
                replace(drafts, body, slot, child, labels)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn captured_array<'a>(
    constants: &[Constant],
    body: &'a Block,
    record: ValueId,
    field: u32,
) -> Option<(&'a Arm, ValueId)> {
    let (_, Operation::If { yes, no, .. }) = producer(body, record)? else {
        return None;
    };
    let column = |arm: &Arm| {
        let Exit::Yield { value: Some(slot) } = arm.body.exit else {
            return None;
        };
        let (_, Operation::RecordNew { fields }) = producer(&arm.body, slot)? else {
            return None;
        };
        Some(fields.iter().find(|entry| entry.field == field)?.value)
    };
    for (present, absent) in [(yes, no), (no, yes)] {
        let slot = column(present)?;
        if let Some((_, Operation::ArrayNew { .. })) = producer(&present.body, slot)
            && let Some((_, Operation::Constant { constant })) =
                producer(&absent.body, column(absent)?)
            && let Constant::Value {
                value: Literal::Array { elements },
                ..
            } = &constants[constant.0 as usize]
            && elements.is_empty()
        {
            return Some((present, slot));
        }
    }
    None
}

impl From<commonfabric_core_store::schema::projection::Field> for Field {
    fn from(f: commonfabric_core_store::schema::projection::Field) -> Self {
        Self {
            wrapped: f.wrapped,
            reason: f.reason,
            value: f.value,
            labels: f.labels,
            references: f.references,
        }
    }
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
    fn an_unopened_list_under_a_finished_root_is_not_a_complete_empty_list() {
        use crate::browser_fixture as fixture;
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let root = ViewId(1);
        let mut view = plan.views[&fixture::VIEW].clone();
        view.inputs.clear();
        view.template = Some(TemplateId(1));
        plan.views.insert(root, view);
        let mut region = plan.templates[&TemplateId(0)].clone();
        region.view = root;
        region.root = TemplateNode::List {
            view: fixture::VIEW,
            item: TemplateId(0),
            key: ElementIdentity::Input { from: NodeId(0) },
            window: Window {
                order: vec![],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        };
        plan.templates.insert(TemplateId(2), region.clone());
        region.root = TemplateNode::Region {
            selector: HoleId(0),
            arms: [(1, TemplateId(2))].into(),
            default: None,
        };
        plan.templates.insert(TemplateId(1), region);
        let held = |image| held_lists(&plan, &BrowserPolicy::default(), root, &image);
        assert!(held(window(1)).is_empty());
        assert!(held(Image::new()).contains(&fixture::REL));
        let mut finished = Image::new();
        finished.insert((fixture::VIEW, 1), Output::default());
        assert!(held(finished).is_empty());
    }

    /// The page passes columns 10 to 19 to a part. Column 10 is also a hole of the
    /// page. Its own events, the verb and the query that it passes and the order of
    /// its list read the others, except 16 and 17.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_columns_that_nothing_but_a_part_reads_are_captures_of_the_part() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let (query, sub_plan) = (plan.views[&fixture::VIEW].query, SubPlanUseId(0));
        let mut reads = |field| {
            let mut function = plan.functions[0].clone();
            function.calls.clear();
            function.body.instructions = vec![Instruction {
                result: Some(TypeId(0)),
                operation: Operation::RowGet {
                    row: ValueId(0),
                    field: FieldId(field),
                },
            }];
            plan.functions.push(function);
            FunctionId(plan.functions.len() as u32 - 1)
        };
        let [shared, own] = [15, 17].map(&mut reads);
        let column = |field| Binding::Column {
            field: FieldId(field),
        };
        plan.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                target: SubPlanTarget::Plan {
                    hash: PlanHash([1; 32]),
                },
                mode: SubPlanMode::Once,
                bindings: [(InputId(16), column(16))].into(),
                site: SiteId([3; 32]),
            },
        );
        let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
        template.holes.get_mut(&HoleId(0)).unwrap().field = FieldId(10);
        let mut button = template.root.clone();
        let TemplateNode::Element { events, .. } = &mut button else {
            unreachable!()
        };
        let event = events.get_mut(&Text::from("click")).unwrap();
        event.target = EventBindingTarget::VerbRef {
            reference: column(12),
        };
        event.arguments = [
            EventArgument::Column { field: FieldId(11) },
            EventArgument::GuestRow {
                name: "row".into(),
                collection: FieldId(13),
            },
            EventArgument::Compute { function: shared },
        ]
        .into_iter()
        .enumerate()
        .map(|(at, argument)| (FieldId(at as u32), argument))
        .collect();
        let verb = Binding::Verb {
            handler: fixture::HANDLER,
            state: [(ParameterId(0), column(14))].into(),
        };
        let mut bindings: PlanTable<_, _> = (10..15)
            .map(|field| (InputId(field), column(field)))
            .collect();
        bindings.insert(InputId(15), Binding::Compute { function: shared });
        bindings.insert(InputId(17), Binding::Compute { function: own });
        for field in [18, 19] {
            bindings.insert(InputId(field), column(field));
        }
        bindings.insert(InputId(20), verb);
        let captured = [(ParameterId(0), column(18))].into();
        bindings.insert(InputId(21), Binding::Query { query, captured });
        template.root = TemplateNode::Fragment {
            children: vec![button, TemplateNode::Application { sub_plan, bindings }],
        };
        let mut list = plan.templates[&TemplateId(0)].clone();
        list.view = ViewId(1);
        list.root = TemplateNode::List {
            view: fixture::VIEW,
            item: TemplateId(0),
            key: ElementIdentity::Input { from: NodeId(0) },
            window: Window {
                order: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(19) },
                    direction: Direction::Ascending,
                }],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        };
        plan.templates.insert(TemplateId(1), list);
        let captures = |plan: &ExecutablePlan| part_captures(plan, query);
        assert_eq!(captures(&plan), [FieldId(16), FieldId(17)].into());

        // A handler that looks up the rows of the page reads all their columns.
        let TemplateNode::Fragment { children } =
            &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
        else {
            unreachable!()
        };
        let TemplateNode::Element { events, .. } = &mut children[0] else {
            unreachable!()
        };
        let event = events.get_mut(&Text::from("click")).unwrap();
        event.lookups = vec![EventLookup {
            query,
            parameters: Default::default(),
        }];
        assert_eq!(captures(&plan), PlanSet::new());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_column_that_cannot_be_read_stays_and_the_next_one_is_emptied() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let mut add = |ty| {
            plan.types.push(ty);
            TypeId(plan.types.len() as u32 - 1)
        };
        let ty = FieldType {
            ty: add(TypeDef::String),
            optional: false,
            requires_integrity: None,
        };
        let fields = [10, 11].map(|field| (FieldId(field), ty.clone()));
        let row_type = add(TypeDef::Row {
            fields: fields.into(),
        });
        plan.views.get_mut(&fixture::VIEW).unwrap().row_type = row_type;
        let sub_plan = SubPlanUseId(0);
        let target = SubPlanTarget::Plan {
            hash: PlanHash([1; 32]),
        };
        let bindings = [10, 11].map(|field| {
            let field = FieldId(field);
            (InputId(field.0), Binding::Column { field })
        });
        plan.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                target,
                mode: SubPlanMode::Once,
                bindings: bindings.into(),
                site: SiteId([3; 32]),
            },
        );
        plan.templates.get_mut(&TemplateId(0)).unwrap().root = TemplateNode::Application {
            sub_plan,
            bindings: Default::default(),
        };
        let mut labels = LabelDictionary::new();
        let words = Datum::new(Value::Text("words".into()), labels.public());
        let read = Field::pack(&plan, &ty, &words, &labels).unwrap();
        let unread = Field {
            labels: vec![],
            ..read.clone()
        };
        let mut image = window(1);
        let mut output = image.remove(&(ViewId(1), 0)).unwrap();
        output.rows[0].fields = [(10, unread.clone()), (11, read)].into();
        image.insert((fixture::VIEW, 0), output);

        assert!(empty_captures(&plan, &mut image, &mut labels));
        let fields = &image[&(fixture::VIEW, 0)].rows[0].fields;
        assert_eq!(fields[&10], unread);
        let empty = fields[&11].restore(&plan, &ty, &mut labels).unwrap();
        assert_eq!(*empty.value, Value::Text("".into()));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_value_is_emptied_under_its_own_label_or_stays() {
        use commonfabric_core_kernel::Atom;

        let mut plan = crate::browser_fixture::fixture();
        let mut add = |ty| {
            plan.types.push(ty);
            TypeId(plan.types.len() as u32 - 1)
        };
        let field = |ty, optional| FieldType {
            ty,
            optional,
            requires_integrity: None,
        };
        let text = add(TypeDef::String);
        let list = add(TypeDef::Array { element: text });
        let record = add(TypeDef::Record {
            fields: [(0, field(text, false)), (1, field(text, true))].into(),
        });
        let mut labels = LabelDictionary::new();
        let mut private = |name: &str| {
            let reader = Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity: vec![],
            };
            labels.intern(reader).unwrap()
        };
        let [one, other] = ["one", "other"].map(&mut private);
        let words = |label: &TimedLabel| Datum::new(Value::Text("words".into()), label.clone());
        let blank = Datum::new(Value::Text("".into()), one.clone());
        let all = |value| Datum::new(value, one.clone());
        let emptied = |ty, optional, value: &Datum| emptied(&plan, ty, optional, value);

        assert_eq!(emptied(text, false, &words(&one)), blank);
        let some = all(Value::Some(words(&one)));
        assert_eq!(emptied(text, true, &some), all(Value::Undefined));
        let items = all(Value::Array(vec![words(&one), words(&one)]));
        assert_eq!(emptied(list, false, &items), all(Value::Array(vec![])));
        let parts = |first| all(Value::Record([(0, first), (1, words(&one))].into()));
        assert_eq!(emptied(record, false, &parts(words(&one))), parts(blank));

        // An empty list has no items to carry their labels.
        for (ty, optional, mixed) in [
            (
                list,
                false,
                all(Value::Array(vec![words(&one), words(&other)])),
            ),
            (record, false, parts(words(&other))),
            (text, true, all(Value::Some(words(&other)))),
        ] {
            assert_eq!(emptied(ty, optional, &mixed), mixed);
        }
    }

    #[test]
    fn a_draft_reaches_a_row_through_a_value_the_rows_share() {
        let ty = TypeId(0);
        let block = |parameters, operations: Vec<(bool, Operation)>, result| Block {
            parameters: vec![ty; parameters],
            result: None,
            instructions: operations
                .into_iter()
                .map(|(result, operation)| Instruction {
                    result: result.then_some(ty),
                    operation,
                })
                .collect(),
            exit: Exit::Return {
                value: Some(ValueId(result)),
            },
        };
        let entry = |field, value| RecordEntry {
            field,
            value: ValueId(value),
        };
        let assign = Operation::LocalSet {
            local: LocalId(0),
            value: ValueId(0),
        };
        // The assignment has no result and so takes no slot.
        let list = Operation::ArrayNew {
            elements: vec![ValueId(0)],
        };
        let fields = vec![entry(0, 1), entry(1, 3)];
        let packed = vec![entry(0, 2)];
        let once = block(
            1,
            vec![
                (false, assign.clone()),
                (true, list.clone()),
                (true, list),
                (true, Operation::RecordNew { fields: packed }),
                (true, Operation::RecordNew { fields }),
            ],
            4,
        );
        // The parameters are the draft, a shared list, a record with another
        // shared list, and the row.
        let fields = vec![entry(0, 0), entry(1, 1), entry(2, 3), entry(3, 4)];
        let get = Operation::RecordGet {
            record: ValueId(2),
            field: 0,
        };
        let row = block(
            4,
            vec![
                (false, assign),
                (true, get),
                (true, Operation::RecordNew { fields }),
            ],
            5,
        );

        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let text = |value: &str| Datum::new(Value::Text(value.into()), public.clone());
        let output = |draft: &str| {
            let list = Datum::new(Value::Array(vec![text(draft)]), public.clone());
            let fields = [
                (0, text(draft)),
                (1, list.clone()),
                (2, text("row")),
                (3, list),
            ];
            Datum::new(Value::Record(fields.into_iter().collect()), public.clone())
        };
        let plan = crate::browser_fixture::fixture();
        let drafts = Drafts {
            plan: &plan,
            copies: PlanMap::from([(ValueId(0), text("new"))]),
            shared: PlanMap::from([
                (ValueId(1), (&once, ValueId(1))),
                (ValueId(2), (&once, ValueId(3))),
            ]),
        };
        let mut datum = output("old");
        replace(&drafts, &row, ValueId(5), &mut datum, &mut labels).unwrap();
        assert_eq!(datum, output("new"));
    }

    // A session input that is optional holds its value as `Some`.
    #[test]
    fn a_draft_in_an_optional_field_of_a_record_is_the_value_itself() {
        let mut plan = crate::browser_fixture::fixture();
        let mut add = |ty| {
            plan.types.push(ty);
            TypeId(plan.types.len() as u32 - 1)
        };
        let text = add(TypeDef::String);
        let field = |ty, optional| FieldType {
            ty,
            optional,
            requires_integrity: None,
        };
        let card = add(TypeDef::Record {
            fields: [(0, field(text, true))].into(),
        });
        let row = add(TypeDef::Row {
            fields: [
                (FieldId(0), field(card, false)),
                (FieldId(1), field(text, true)),
            ]
            .into(),
        });
        let record = |ty, values: &[u32]| Instruction {
            result: Some(ty),
            operation: Operation::RecordNew {
                fields: (0..)
                    .zip(values)
                    .map(|(field, &value)| RecordEntry {
                        field,
                        value: ValueId(value),
                    })
                    .collect(),
            },
        };
        let body = Block {
            parameters: vec![text],
            result: None,
            instructions: vec![record(card, &[0]), record(row, &[1, 0])],
            exit: Exit::Return {
                value: Some(ValueId(2)),
            },
        };

        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let datum = |value| Datum::new(value, public.clone());
        let content = |draft: &str| datum(Value::Text(draft.into()));
        let some = |draft: &str| datum(Value::Some(content(draft)));
        let output = |draft: &str| {
            let card = datum(Value::Record([(0, content(draft))].into()));
            datum(Value::Record([(0, card), (1, some(draft))].into()))
        };
        let drafts = Drafts {
            plan: &plan,
            copies: PlanMap::from([(ValueId(0), some("new"))]),
            shared: PlanMap::new(),
        };
        let mut datum = output("old");
        replace(&drafts, &body, ValueId(2), &mut datum, &mut labels).unwrap();
        assert_eq!(datum, output("new"));
    }

    #[test]
    fn window_edits_decode_only_changed_records_and_refresh_ordinals() {
        use crate::browser_fixture as fixture;
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let slot = (fixture::VIEW, 0);
        let query = (plan.views[&fixture::VIEW].query, 0);
        let mut before = Image::new();
        let mut output = window(50).remove(&(ViewId(1), 0)).unwrap();
        for row in &mut output.rows {
            row.fields.insert(
                fixture::KEY.0,
                Field {
                    value: Some(Stored::Int(1)),
                    ..withheld()
                },
            );
        }
        before.insert(slot, output);
        let mut labels = LabelDictionary::default();
        let old = restore(&plan, &before, &mut labels).unwrap();
        let mut after = before.clone();
        let rows = &mut after.get_mut(&slot).unwrap().rows;
        rows.rotate_right(1);
        rows[3].fields.get_mut(&fixture::KEY.0).unwrap().value = Some(Stored::Int(2));
        rows[8]
            .label
            .confidentiality
            .push(vec![Atom::User("reader".into())]);
        let edits = diff(&before, &after);
        let mut staged = before.clone();
        apply(&mut staged, &edits).unwrap();
        let next =
            restore_delta(&plan, &staged, &mut labels, Some((&before, &old, &edits))).unwrap();
        let fresh = restore(&plan, &after, &mut labels).unwrap();
        for (i, row) in next[&query].as_ref().unwrap().rows.iter().enumerate() {
            let expected = &fresh[&query].as_ref().unwrap().rows[i];
            assert_eq!(row.id, expected.id);
            assert_eq!(row.record, expected.record);
            assert!(matches!(*row.order, QueryOrder::Ordinal(n) if n == i as u64));
            let prior = &old[&query].as_ref().unwrap().rows[(i + 49) % 50];
            assert_eq!(
                Rc::ptr_eq(&row.record.value, &prior.record.value),
                !matches!(i, 3 | 8)
            );
        }
    }

    #[test]
    fn emptying_an_alias_restores_records_from_the_remaining_view() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let view = ViewId(1);
        let query = (plan.views[&fixture::VIEW].query, 0);
        plan.views.insert(view, plan.views[&fixture::VIEW].clone());
        let mut before = window(1);
        let row = &mut before.get_mut(&(view, 0)).unwrap().rows[0];
        row.fields.insert(
            fixture::KEY.0,
            Field {
                value: Some(Stored::Int(2)),
                ..withheld()
            },
        );
        let mut other = before[&(view, 0)].clone();
        other.rows[0].fields.get_mut(&fixture::KEY.0).unwrap().value = Some(Stored::Int(1));
        before.insert((fixture::VIEW, 0), other);
        let mut labels = LabelDictionary::default();
        let old = restore(&plan, &before, &mut labels).unwrap();
        let mut after = before.clone();
        after.get_mut(&(view, 0)).unwrap().rows.clear();
        let edits = diff(&before, &after);
        let next =
            restore_delta(&plan, &after, &mut labels, Some((&before, &old, &edits))).unwrap();
        let fresh = restore(&plan, &after, &mut labels).unwrap();
        assert_ne!(
            next[&query].as_ref().unwrap().rows[0].record,
            old[&query].as_ref().unwrap().rows[0].record
        );
        assert_eq!(
            next[&query].as_ref().unwrap().rows[0].record,
            fresh[&query].as_ref().unwrap().rows[0].record
        );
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

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_address_of_a_part_replaces_only_its_reference() {
        let (view, column) = (ViewId(1), 0);
        let mut image = window(2);
        for row in &mut image.get_mut(&(view, 0)).unwrap().rows {
            let reference = Field {
                value: Some(Stored::Ref(*row.id.as_bytes())),
                labels: vec![Label::default()],
                ..withheld()
            };
            row.fields.insert(column, reference);
        }
        let before = image.clone();
        let id = image[&(view, 0)].rows[1].id;
        for opening in [Opening::Asks, Opening::Public, Opening::Private] {
            let part = PartAddress {
                opening,
                address: "cf://host/did:key:z/cfrow1:00".into(),
            };
            let parts = [((view, id, FieldId(column)), part.clone())];
            release_parts(&mut image, &parts.into_iter().collect());
            let rows = &image[&(view, 0)].rows;
            assert_eq!(rows[0], before[&(view, 0)].rows[0]);
            let Some(Stored::Opaque(bytes)) = &rows[1].fields[&column].value else {
                panic!("No address")
            };
            assert_eq!(PartAddress::decode(bytes), Some(part));
        }
        assert_eq!(PartAddress::decode(&[]), None);
        assert_eq!(PartAddress::decode(b"\x03cf://host"), None);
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

    #[test]
    fn a_local_depends_only_on_what_is_assigned_to_it() {
        let ty = TypeId(0);
        let step = |result: bool, operation| Instruction {
            result: result.then_some(ty),
            operation,
        };
        let set = |local, value| Operation::LocalSet {
            local: LocalId(local),
            value: ValueId(value),
        };
        let get = |local| Operation::LocalGet {
            local: LocalId(local),
        };
        let arm = |instructions| {
            let body = Block {
                parameters: vec![],
                result: None,
                instructions,
                exit: Exit::Yield { value: None },
            };
            Box::new(Arm {
                arguments: vec![],
                body,
            })
        };
        let choose = |condition, yes| Operation::If {
            condition: ValueId(condition),
            yes: arm(yes),
            no: arm(vec![]),
        };
        // Slot 0 is the draft and slot 1 is a value of the row.
        let body = Block {
            parameters: vec![ty; 2],
            result: None,
            instructions: vec![
                step(false, set(0, 0)),
                step(false, set(1, 1)),
                // The draft decides whether this assignment occurs.
                step(false, choose(0, vec![step(false, set(2, 1))])),
                step(true, get(0)),
                step(true, get(1)),
                step(true, get(2)),
                // Each choice reads a local only inside its block.
                step(true, choose(1, vec![step(true, get(0))])),
                step(true, choose(1, vec![step(true, get(1))])),
            ],
            exit: Exit::Return { value: None },
        };
        let slots = dependents(&body, PlanSet::from([ValueId(0)]));
        assert_eq!(slots, [0, 2, 4, 5].map(ValueId).into());
    }

    #[test]
    fn a_nested_pattern_takes_no_column_that_its_template_replaces() {
        let mut plan = crate::browser_fixture::fixture();
        let column = |field| Binding::Column {
            field: FieldId(field),
        };
        let site = SubPlanUseId(0);
        plan.sub_plans = [(
            site,
            SubPlanUse {
                site: SiteId([0; 32]),
                target: SubPlanTarget::Reference {
                    interface: InterfaceId(0),
                },
                bindings: [(InputId(0), column(10)), (InputId(1), column(11))].into(),
                mode: SubPlanMode::PerRow {
                    query: crate::browser_fixture::QUERY,
                },
            },
        )]
        .into();
        let node = TemplateNode::Application {
            sub_plan: site,
            bindings: [(InputId(0), column(12))].into(),
        };
        assert_eq!(
            captured_fields(&plan, &node),
            [FieldId(11), FieldId(12)].into()
        );
    }
}
