//! Declarative render snapshots and incremental change lists.

use std::rc::Rc;

use commonfabric_core_ir::{identity::Id, plan::*};

use crate::{Datum, Refusal, Value, eval::OutputRow};

/// A mounted instance or the implicit instance of an active region.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum InstanceRef {
    Explicit(u32),
    Region(Box<InstanceRef>, u32),
}

/// The numbered list occurrence in its template instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListRef {
    pub instance: InstanceRef,
    pub list: u32,
}

/// Destination of a new explicit mount.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Parent {
    Root,
    ListItem(ListRef),
}

/// A template registered under its verified plan hash and template number.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Registration {
    pub plan: PlanHash,
    pub id: TemplateId,
    pub definition: PlanTemplate,
    /// Browser projection slots in document order, populated at publication.
    pub list_windows: Vec<u32>,
    pub constants: PlanTable<ConstantId, Literal>,
    /// Names of the string literal unions that fill holes, with stored tags.
    pub cases: Vec<(HoleId, u32, Text)>,
}

/// A command consumed by the host renderer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Mount {
        instance: u32,
        plan: PlanHash,
        template: TemplateId,
        parent: Parent,
    },
    Unmount {
        instance: InstanceRef,
    },
    SetHole {
        instance: InstanceRef,
        hole: HoleId,
        value: Datum,
    },
    SetRegion {
        instance: InstanceRef,
        region: u32,
        arm: Option<u32>,
    },
    ListInsert {
        list: ListRef,
        key: Id,
        before: Option<Id>,
        item: u32,
    },
    ListMove {
        list: ListRef,
        key: Id,
        before: Option<Id>,
    },
    ListRemove {
        list: ListRef,
        key: Id,
    },
    Rekey {
        list: ListRef,
        from: Id,
        to: Id,
    },
    Refused {
        event: Option<Vec<u8>>,
    },
}

/// Templates are registered before the DOM changes in the same batch.
#[derive(Clone, Default, Debug, Eq, PartialEq)]
pub struct RenderBatch {
    pub templates: Vec<Registration>,
    pub changes: Vec<Change>,
}

impl RenderBatch {
    pub(crate) fn append(&mut self, mut next: Self) {
        self.templates.append(&mut next.templates);
        self.changes.append(&mut next.changes);
    }
}

/// One view's rendered hierarchy before numeric mount IDs are assigned.
pub(crate) struct Scene {
    pub plan: PlanHash,
    pub root: Option<Node>,
    pub registrations: PlanTable<TemplateId, Registration>,
}

pub(crate) struct Node {
    template: TemplateId,
    row: Option<OutputRow>,
    holes: Rc<PlanTable<HoleId, Datum>>,
    leaf_cost: usize,
    regions: Vec<(Option<u32>, Option<Node>)>,
    lists: Vec<Vec<(Id, Node)>>,
    slots: Vec<Slot>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Scene {
    /// Visit the owners in a fresh mount's command order. Lists mount from
    /// the end so each item can name its already mounted successor.
    pub(crate) fn visit_owners(self, mut visit: impl FnMut(TemplateId, OutputRow)) {
        fn walk(node: Node, visit: &mut impl FnMut(TemplateId, OutputRow)) {
            if let Some(row) = node.row {
                visit(node.template, row);
            }
            for (_, child) in node.regions {
                if let Some(child) = child {
                    walk(child, visit);
                }
            }
            for list in node.lists {
                for (_, child) in list.into_iter().rev() {
                    walk(child, visit);
                }
            }
        }
        if let Some(root) = self.root {
            walk(root, &mut visit);
        }
    }
}

#[derive(Clone)]
enum Slot {
    Application(SubPlanUseId, Rc<PlanTable<InputId, Binding>>),
    Member(InterfaceId, ViewId, Option<Id>),
}

impl Scene {
    /// Combines one prediction with its preceding visible snapshot before diffing.
    pub(crate) fn predict(
        &mut self,
        mut next: Self,
        template: TemplateId,
        holes: &PlanKeys<HoleId>,
    ) {
        fn visit(
            current: &mut Node,
            next: &mut Node,
            template: TemplateId,
            holes: &PlanKeys<HoleId>,
            definitions: &PlanTable<TemplateId, Registration>,
        ) {
            if current.template != next.template {
                return;
            }
            if current.template == template {
                let def = &definitions[&template].definition;
                // A fully covered projection can also change the owning row.
                if def.holes.iter().all(|(key, hole)| {
                    holes.contains(key) && !matches!(hole.sink, SinkClass::Trusted { .. })
                }) {
                    current.row = next.row.clone();
                }
                for id in holes {
                    let hole = &def.holes[id];
                    if matches!(hole.sink, SinkClass::Trusted { .. }) {
                        continue;
                    }
                    if let Some(value) = next.holes.get(id) {
                        Rc::make_mut(&mut current.holes).insert(*id, value.clone());
                    } else {
                        Rc::make_mut(&mut current.holes).remove(id);
                    }
                    if let (Some(old), Some(new)) = (&mut current.row, &next.row)
                        && let (Ok(fields), Ok(values)) = (old.fields(), new.fields())
                    {
                        let mut fields = fields.clone();
                        match values.get(&hole.field.0) {
                            Some(v) => {
                                fields.insert(hole.field.0, v.clone());
                            }
                            None => {
                                fields.remove(&hole.field.0);
                            }
                        }
                        old.record = Datum::new(Value::Record(fields), new.record.label.clone());
                    }
                }
                let mut selectors = Vec::new();
                fn collect(node: &TemplateNode, out: &mut Vec<HoleId>) {
                    match node {
                        TemplateNode::Region { selector, .. } => out.push(*selector),
                        TemplateNode::Element { children, .. }
                        | TemplateNode::Fragment { children }
                        | TemplateNode::Component { children, .. } => {
                            for child in children {
                                collect(child, out)
                            }
                        }
                        _ => {}
                    }
                }
                collect(&def.root, &mut selectors);
                for (index, key) in selectors.iter().enumerate() {
                    if holes.contains(key)
                        && !matches!(def.holes[key].sink, SinkClass::Trusted { .. })
                    {
                        // The whole selected subtree is already the prediction.
                        // Leave no child to visit again below.
                        current.regions[index] = std::mem::take(&mut next.regions[index]);
                    }
                }
            }
            for ((_, old), (_, new)) in current.regions.iter_mut().zip(&mut next.regions) {
                if let (Some(old), Some(new)) = (old, new) {
                    visit(old, new, template, holes, definitions)
                }
            }
            for (list, new) in current.lists.iter_mut().zip(&mut next.lists) {
                for (id, child) in list {
                    if let Some((_, node)) = new.iter_mut().find(|(key, _)| key == id) {
                        visit(child, node, template, holes, definitions)
                    }
                }
            }
        }
        if let (Some(current), Some(new)) = (&mut self.root, &mut next.root) {
            visit(current, new, template, holes, &next.registrations);
            self.registrations.extend(next.registrations);
        }
    }
}

type ReadView<'a> = dyn FnMut(ViewId, Option<&Window>) -> Result<Vec<OutputRow>, Refusal> + 'a;
type ShowHole<'a> =
    dyn FnMut(TemplateId, HoleId, Target, &Datum) -> Result<Option<Datum>, Refusal> + 'a;
/// Whether a shelf may draw a row: see [`crate::cfc::fits_shelf`].
type FitsShelf<'a> = dyn FnMut(&Datum) -> Result<bool, Refusal> + 'a;

pub(crate) fn scene(
    plan: &ExecutablePlan,
    hash: PlanHash,
    view: ViewId,
    rows: &[OutputRow],
    previous: Option<&Mounted>,
    read: &mut ReadView<'_>,
    show_hole: &mut ShowHole<'_>,
    fits_shelf: &mut FitsShelf<'_>,
) -> Result<Scene, Refusal> {
    let mut builder = Builder {
        plan,
        hash,
        registrations: PlanTable::new(),
        targets: PlanTable::new(),
        selectors: PlanTable::new(),
        applications: PlanTable::new(),
        read,
        show_hole,
        fits_shelf,
        budget: 65_536,
    };
    let root = plan
        .views
        .get(&view)
        .ok_or(Refusal::Missing)?
        .template
        .map(|template| {
            builder.node(
                template,
                rows.first(),
                0,
                previous.filter(|m| m.plan == hash),
                false,
            )
        })
        .transpose()?;
    Ok(Scene {
        plan: hash,
        root,
        registrations: builder.registrations,
    })
}

struct Builder<'p, 'r, 's> {
    plan: &'p ExecutablePlan,
    hash: PlanHash,
    registrations: PlanTable<TemplateId, Registration>,
    targets: PlanTable<TemplateId, PlanTable<HoleId, Target>>,
    /// The holes of each template that select a region inside a shelf.
    selectors: PlanTable<TemplateId, PlanKeys<HoleId>>,
    applications: PlanTable<(TemplateId, usize), Rc<PlanTable<InputId, Binding>>>,
    read: &'r mut ReadView<'s>,
    show_hole: &'r mut ShowHole<'s>,
    fits_shelf: &'r mut FitsShelf<'s>,
    budget: usize,
}

impl Builder<'_, '_, '_> {
    fn node(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
        previous: Option<&Mounted>,
        // The template is an arm or an item drawn inside a shelf.
        shelf: bool,
    ) -> Result<Node, Refusal> {
        if depth >= 32 {
            return Err(Refusal::Limit);
        }
        let definition = self.plan.templates.get(&id).ok_or(Refusal::Missing)?;
        if !self.registrations.contains_key(&id) {
            let mut constants = PlanTable::new();
            collect_constants(self.plan, &definition.root, &mut constants);
            let targets = hole_targets(&definition.root);
            let mut registered = definition.clone();
            for (&hole, target) in &targets {
                if target.style && definition.holes[&hole].sink == SinkClass::Attribute {
                    registered
                        .holes
                        .get_mut(&hole)
                        .ok_or(Refusal::Missing)?
                        .sink = SinkClass::Style;
                }
            }
            let mut cases = Vec::new();
            for (&id, hole) in &definition.holes {
                if let Some(TypeDef::Enum { cases: names }) = present_type(self.plan, hole.ty) {
                    for (&tag, name) in names {
                        cases.push((id, tag, name.clone()));
                    }
                }
            }
            self.targets.insert(id, targets);
            self.selectors
                .insert(id, targets::shelf_selectors(&definition.root));
            self.registrations.insert(
                id,
                Registration {
                    plan: self.hash,
                    id,
                    definition: registered,
                    list_windows: Vec::new(),
                    constants,
                    cases,
                },
            );
        }
        let previous = previous.filter(|m| m.template == id);
        // A leaf has no structural choices. Recheck every sink against the
        // current display before sharing any previously published bindings.
        let leaf = previous.filter(|old| {
            old.leaf_cost != 0
                && old.row.as_ref().zip(row).is_some_and(|(r, row)| {
                    r.id == row.id
                        && Rc::ptr_eq(&r.record.value, &row.record.value)
                        && r.record.label == row.record.label
                })
        });
        let mut node = Node {
            template: id,
            row: row.cloned(),
            holes: leaf.map(|m| m.holes.clone()).unwrap_or_default(),
            leaf_cost: leaf.map_or(0, |m| m.leaf_cost),
            regions: Vec::new(),
            lists: Vec::new(),
            slots: Vec::new(),
        };
        let targets = &self.targets[&id];
        let selectors = &self.selectors[&id];
        if let Some(row) = row {
            for (key, hole) in &definition.holes {
                let mut target = targets.get(key).copied().unwrap_or_default();
                if shelf || selectors.contains(key) {
                    target = target.within_shelf();
                }
                let checked = match row.field(hole.field) {
                    // A position without a value shows nothing (LANG-92).
                    Ok(value) if value.reason().is_none() => {
                        (self.show_hole)(id, *key, target, value)?
                    }
                    _ => None,
                };
                if leaf.is_none() {
                    if let Some(value) = checked {
                        Rc::make_mut(&mut node.holes).insert(*key, value);
                    }
                    continue;
                }
                if hole.sink != SinkClass::Title && !targets.contains_key(key) {
                    continue;
                }
                let shown = checked
                    .map(|v| display_value(self.plan, hole, target, v))
                    .transpose()?;
                if node.holes.get(key) != shown.as_ref() {
                    let bindings = Rc::make_mut(&mut node.holes);
                    if let Some(value) = shown {
                        bindings.insert(*key, value);
                    } else {
                        bindings.remove(key);
                    }
                }
            }
        }
        if let Some(old) = leaf {
            self.budget = self
                .budget
                .checked_sub(old.leaf_cost)
                .ok_or(Refusal::Limit)?;
            return Ok(node);
        }
        let start = self.budget;
        self.visit(&definition.root, &mut node, depth, previous, shelf)?;
        if node.regions.is_empty() && node.lists.is_empty() && node.slots.is_empty() {
            node.leaf_cost = start - self.budget;
        }
        Rc::make_mut(&mut node.holes).retain(|hole, _| {
            definition.holes[hole].sink == SinkClass::Title || self.targets[&id].contains_key(hole)
        });
        for (id, datum) in Rc::make_mut(&mut node.holes).iter_mut() {
            let target = self.targets[&node.template].get(id).copied();
            let hole = &definition.holes[id];
            *datum = display_value(self.plan, hole, target.unwrap_or_default(), datum.clone())?;
        }
        Ok(node)
    }

    fn visit(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
        previous: Option<&Mounted>,
        shelf: bool,
    ) -> Result<(), Refusal> {
        self.budget = self.budget.checked_sub(1).ok_or(Refusal::Limit)?;
        let shelf = shelf || targets::is_shelf(template);
        match template {
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => {
                for child in children {
                    self.visit(child, node, depth, previous, shelf)?;
                }
            }
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let value = node.holes.get(selector);
                let arm = value.and_then(selector_arm);
                let unavailable = node.row.as_ref().is_some_and(|row| {
                    let field = self.plan.templates[&node.template].holes[selector].field;
                    row.field(field).is_ok_and(|v| v.reason().is_some())
                });
                // A shelf draws no arm, the default included, for a choice
                // it was not shown: which arm is drawn says what was chosen.
                let withheld = shelf && value.is_none_or(targets::not_private);
                let template = value
                    .map_or(*default, |value| selected(value, arms, *default))
                    .filter(|_| !unavailable && !withheld);
                let child = template
                    .map(|template| self.node(template, node.row.as_ref(), depth + 1, None, shelf))
                    .transpose()?;
                node.regions.push((arm, child));
            }
            TemplateNode::List {
                view, window, item, ..
            } => {
                let rows = (self.read)(*view, Some(window))?;
                let mut list = Vec::with_capacity(rows.len());
                let mut seen = crate::Positions::default();
                let old = previous.and_then(|m| m.lists.get(node.lists.len()));
                let mut positions = None;
                for row in &rows {
                    // That a row exists is shown by drawing it.
                    if shelf && !(self.fits_shelf)(&row.record)? {
                        continue;
                    }
                    if crate::position(&mut seen, row.id, list.len()) != list.len() {
                        return Err(Refusal::InvalidInput);
                    }
                    let prior = old.and_then(|items| {
                        crate::previous_position(
                            items,
                            &mut positions,
                            list.len(),
                            row.id,
                            |item| item.0,
                        )
                        .map(|i| &items[i].1)
                    });
                    list.push((
                        row.id,
                        self.node(*item, Some(row), depth + 1, prior, shelf)?,
                    ));
                }
                node.lists.push(list);
            }
            TemplateNode::Application { sub_plan, bindings } => {
                let key = (node.template, node.slots.len());
                let capture = self.applications.get(&key).cloned().unwrap_or_else(|| {
                    let capture = Rc::new(bindings.clone());
                    self.applications.insert(key, capture.clone());
                    capture
                });
                node.slots.push(Slot::Application(*sub_plan, capture));
            }
            TemplateNode::MemberView {
                member,
                interface,
                view,
            } => {
                let target = match node.holes.get(member).map(|datum| &*datum.value) {
                    Some(Value::Reference(crate::Reference::Handle(id))) => Some(*id),
                    Some(Value::Undefined) | None => None,
                    _ => return Err(Refusal::InvalidInput),
                };
                node.slots.push(Slot::Member(*interface, *view, target));
            }
            _ => {}
        }
        Ok(())
    }
}

/// The type of a value that is present.
fn present_type(plan: &ExecutablePlan, ty: TypeId) -> Option<&TypeDef> {
    let mut ty = plan.types.get(ty.0 as usize)?;
    while let TypeDef::Optional { value } = ty {
        ty = plan.types.get(value.0 as usize)?;
    }
    Some(ty)
}

/// Replaces a string literal's tag by its name and a scalar union by the value
/// of its case, which is what a person sees. A union becomes `Some`, so its
/// label still covers the payload. A union of records keeps its case. Returns
/// `None` when the value does not have the declared type.
pub fn displayed(plan: &ExecutablePlan, ty: TypeId, datum: &Datum) -> Option<Datum> {
    let (ty, inner) = match (present_type(plan, ty)?, &*datum.value) {
        (TypeDef::Enum { cases }, Value::Enum(tag)) => {
            let name = Value::Text(cases.get(tag)?.clone());
            return Some(Datum::new(name, datum.label.clone()));
        }
        (_, Value::Some(inner)) => (ty, inner),
        (TypeDef::Union { cases }, Value::Union { tag, payload })
            if matches!(
                present_type(plan, *cases.get(tag)?)?,
                TypeDef::Bool
                    | TypeDef::Int
                    | TypeDef::Number
                    | TypeDef::String
                    | TypeDef::Principal
                    | TypeDef::Enum { .. }
            ) =>
        {
            (*cases.get(tag)?, payload)
        }
        _ => return Some(datum.clone()),
    };
    let value = Value::Some(displayed(plan, ty, inner)?);
    Some(Datum::new(value, datum.label.clone()))
}

// Keep the typed row for captures and selectors. The browser receives the
// characters that a review of the same hole signs.
fn display_value(
    plan: &ExecutablePlan,
    hole: &Hole,
    target: Target,
    mut datum: Datum,
) -> Result<Datum, Refusal> {
    // A prediction contains ordinary authored strings or references.
    // Only the checked server projection carries a link destination.
    if matches!(hole.sink, SinkClass::InsideLink | SinkClass::OutsideLink) {
        let shown = match &*datum.value {
            Value::Opaque(bytes) => {
                Value::Text(Text::from_index_key(&bytes.0).map_err(|_| Refusal::InvalidInput)?)
            }
            _ => Value::Undefined,
        };
        datum = Datum::new(shown, datum.label.clone());
        return Ok(datum);
    }
    let shown = match hole.sink {
        SinkClass::Text | SinkClass::Title | SinkClass::Attribute => true,
        // The client names the cases in a component's property, from the shape
        // that its attribute carries. A native control's property has no shape.
        SinkClass::ComponentProperty { .. } => target.native,
        _ => false,
    };
    if shown {
        datum = displayed(plan, hole.ty, &datum).ok_or(Refusal::InvalidInput)?;
    }
    Ok(datum)
}

/// Returns the template that a region shows for its selector's value. A
/// selector without a value shows none (LANG-92).
pub(crate) fn selected(
    value: &Datum,
    arms: &PlanMap<u32, TemplateId>,
    default: Option<TemplateId>,
) -> Option<TemplateId> {
    selector_arm(value)
        .and_then(|arm| arms.get(&arm).copied())
        .or(default)
        .filter(|_| value.reason().is_none())
}

fn selector_arm(value: &Datum) -> Option<u32> {
    match &*value.value {
        Value::Bool(value) => Some(u32::from(*value)),
        Value::Enum(tag) | Value::Union { tag, .. } => Some(*tag),
        Value::Int(value) => u32::try_from(*value).ok(),
        Value::Undefined => Some(0),
        Value::Some(_) => Some(1),
        _ => None,
    }
}

mod targets;
pub(crate) use targets::{Target, bound_text, hole_targets};

fn collect_constants(
    plan: &ExecutablePlan,
    node: &TemplateNode,
    values: &mut PlanTable<ConstantId, Literal>,
) {
    let (attributes, children) = match node {
        TemplateNode::Element {
            attributes,
            children,
            ..
        } => (Some(attributes), children),
        TemplateNode::Component {
            properties,
            children,
            ..
        } => (Some(properties), children),
        TemplateNode::Fragment { children } => (None, children),
        _ => return,
    };
    if let Some(attributes) = attributes {
        for attribute in attributes.values() {
            if let Attribute::Constant { value } = attribute
                && let Some(Constant::Value {
                    value: constant, ..
                }) = plan.constants.get(value.0 as usize)
            {
                values.insert(*value, constant.clone());
            }
        }
    }
    for child in children {
        collect_constants(plan, child, values);
    }
}

/// The renderer's depth-first, per-template event index.
pub(crate) fn event_binding<'a>(
    node: &'a TemplateNode,
    index: &mut usize,
) -> Option<(&'a Text, &'a EventBinding)> {
    let children = match node {
        TemplateNode::Element {
            events, children, ..
        }
        | TemplateNode::Component {
            events, children, ..
        } => {
            if *index < events.len() {
                return events.iter().nth(*index);
            }
            *index -= events.len();
            children
        }
        TemplateNode::Guest { events, .. } => {
            let result = events.iter().nth(*index);
            *index = index.saturating_sub(events.len());
            return result;
        }
        TemplateNode::Fragment { children } => children,
        _ => return None,
    };
    children
        .iter()
        .find_map(|child| event_binding(child, index))
}

mod composition;
pub(crate) use composition::MountedRoot;
pub(crate) use composition::replaced;
pub use composition::{
    ChildKey, ChildSnapshot, Command, ComposedBatch, Composition, SlotRef, Snapshot,
};

mod diff;
pub(crate) use diff::{Mounted, Renderer};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{browser_fixture as fixture, runtime::QueryOrder};
    use commonfabric_core_kernel::LabelDictionary;

    #[test]
    fn a_shelf_holds_its_text_its_branches_and_its_rows() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let (item, arm, fallback) = (TemplateId(1), TemplateId(2), TemplateId(3));
        let mut leaf = plan.templates[&TemplateId(0)].clone();
        leaf.root = TemplateNode::Hole { hole: HoleId(0) };
        for id in [item, arm, fallback] {
            plan.templates.insert(id, leaf.clone());
        }
        let page = |shelf: bool| {
            let children = vec![
                TemplateNode::Hole { hole: HoleId(0) },
                TemplateNode::Region {
                    selector: HoleId(1),
                    arms: [(1, arm)].into(),
                    default: Some(fallback),
                },
                TemplateNode::List {
                    view: fixture::VIEW,
                    item,
                    key: ElementIdentity::Input { from: NodeId(0) },
                    window: Window {
                        order: vec![],
                        anchor: WindowAnchor::Start,
                        direction: Direction::Ascending,
                        offset: None,
                        count: QueryArgument::Constant { id: ConstantId(0) },
                    },
                },
            ];
            if shelf {
                TemplateNode::Component {
                    component: "cf-shelf".into(),
                    properties: Default::default(),
                    events: Default::default(),
                    children,
                }
            } else {
                TemplateNode::Fragment { children }
            }
        };
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        let mut selector = root.holes[&HoleId(0)].clone();
        selector.field = fixture::COUNT;
        root.holes.insert(HoleId(1), selector);
        let public = LabelDictionary::default().public();
        let row = |id, key, count| OutputRow {
            id: Id::from_bytes([id; 32]),
            record: Datum::new(
                Value::Record(
                    [(fixture::KEY.0, key), (fixture::COUNT.0, count)]
                        .map(|(field, value)| {
                            (field, Datum::new(Value::Int(value), public.clone()))
                        })
                        .into(),
                ),
                public.clone(),
            ),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        // In this world a value is the viewer's own when it is not zero,
        // and a row when its key is not zero.
        fn own(datum: &Datum) -> bool {
            match &*datum.value {
                Value::Int(value) => *value != 0,
                Value::Record(fields) => fields.get(&fixture::KEY.0).is_some_and(own),
                _ => false,
            }
        }
        let words = Datum::new(Value::Text(crate::cfc::NOT_PRIVATE.into()), public.clone());
        let rows = vec![row(1, 5, 0), row(2, 0, 0), row(3, 6, 0)];
        let mut draw = |shelf: bool, key, count| {
            plan.templates.get_mut(&TemplateId(0)).unwrap().root = page(shelf);
            let hash = executable_hash(&plan).unwrap();
            scene(
                &plan,
                hash,
                fixture::VIEW,
                &[row(9, key, count)],
                None,
                &mut |_, _| Ok(rows.clone()),
                &mut |_, _, target, value| {
                    Ok(Some(if target.shelf && !own(value) {
                        words.clone()
                    } else {
                        value.clone()
                    }))
                },
                &mut |row| Ok(own(row)),
            )
            .unwrap()
            .root
            .unwrap()
        };
        let int = |value| Datum::new(Value::Int(value), public.clone());
        let drawn = |node: &Node| node.lists[0].iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let ids = |ids: &[u8]| {
            ids.iter()
                .map(|id| Id::from_bytes([*id; 32]))
                .collect::<Vec<_>>()
        };

        // What is the viewer's own is drawn: the text, the chosen arm with
        // the text inside it, and the rows that are theirs.
        let node = draw(true, 7, 1);
        assert_eq!(node.holes.get(&HoleId(0)), Some(&int(7)));
        let (chosen, Some(child)) = &node.regions[0] else {
            panic!("no arm")
        };
        assert_eq!((*chosen, child.template), (Some(1), arm));
        assert_eq!(child.holes.get(&HoleId(0)), Some(&int(7)));
        assert_eq!(drawn(&node), ids(&[1, 3]));
        // A choice the viewer owns that names no arm draws the default.
        let node = draw(true, 7, 4);
        assert_eq!(node.regions[0].1.as_ref().unwrap().template, fallback);

        // A choice that is not theirs draws no arm, the default included,
        // and text that is not theirs is the shelf's words.
        let node = draw(true, 0, 0);
        assert_eq!(node.holes.get(&HoleId(0)), Some(&words));
        assert!(node.regions[0].1.is_none());
        // An arm and an item are held as the shelf that draws them is.
        let node = draw(true, 0, 1);
        let child = node.regions[0].1.as_ref().unwrap();
        assert_eq!(child.holes.get(&HoleId(0)), Some(&words));

        // The same page with no shelf is drawn as it always was.
        let node = draw(false, 0, 0);
        assert_eq!(node.holes.get(&HoleId(0)), Some(&int(0)));
        assert_eq!(node.regions[0].1.as_ref().unwrap().template, fallback);
        assert_eq!(drawn(&node), ids(&[1, 2, 3]));
        assert_eq!(node.lists[0][1].1.holes.get(&HoleId(0)), Some(&int(0)));
    }

    #[test]
    fn list_bindings_follow_their_keys_and_recheck_display_access() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let item = TemplateId(1);
        plan.templates
            .insert(item, plan.templates[&TemplateId(0)].clone());
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        root.holes.clear();
        root.root = TemplateNode::List {
            view: fixture::VIEW,
            item,
            key: ElementIdentity::Input { from: NodeId(0) },
            window: Window {
                order: vec![],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        };
        let hash = executable_hash(&plan).unwrap();
        let public = LabelDictionary::default().public();
        let row = |id, value| OutputRow {
            id: Id::from_bytes([id; 32]),
            record: Datum::new(
                Value::Record(
                    [(
                        fixture::KEY.0,
                        Datum::new(Value::Int(value), public.clone()),
                    )]
                    .into(),
                ),
                public.clone(),
            ),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        let mut renderer = Renderer::default();
        let mut paint = |previous: Option<&Mounted>, rows: Vec<OutputRow>, allowed: bool| {
            let scene = scene(
                &plan,
                hash,
                fixture::VIEW,
                &[],
                previous,
                &mut |_, _| Ok(rows.clone()),
                &mut |_, _, _, v| Ok(allowed.then(|| v.clone())),
                &mut |_| Ok(true),
            )
            .unwrap();
            let mut batch = RenderBatch::default();
            let root = renderer
                .render(previous, scene, &mut batch)
                .unwrap()
                .unwrap();
            (root, batch)
        };
        let first: Vec<_> = (0..50).map(|i| row(i, 1)).collect();
        let (old, _) = paint(None, first.clone(), true);
        let mut next = first;
        next.rotate_right(1);
        next[8] = row(7, 2);
        let (current, batch) = paint(Some(&old), next.clone(), true);
        assert_eq!(
            batch
                .changes
                .iter()
                .filter(|c| matches!(c, Change::SetHole { .. }))
                .count(),
            1
        );
        for (i, (_, child)) in current.lists[0].iter().enumerate() {
            let prior = &old.lists[0][(i + 49) % 50].1;
            assert_eq!(child.instance, prior.instance);
            assert_eq!(Rc::ptr_eq(&child.holes, &prior.holes), i != 8);
        }
        let (hidden, batch) = paint(Some(&current), next, false);
        assert_eq!(batch.changes.len(), 50);
        assert!(hidden.lists[0].iter().all(|(_, m)| m.holes.is_empty()));
    }
}
