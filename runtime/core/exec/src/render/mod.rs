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
    holes: PlanTable<HoleId, Datum>,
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
                        current.holes.insert(*id, value.clone());
                    } else {
                        current.holes.remove(id);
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

pub(crate) fn scene(
    plan: &ExecutablePlan,
    hash: PlanHash,
    view: ViewId,
    rows: &[OutputRow],
    read: &mut ReadView<'_>,
    show_hole: &mut ShowHole<'_>,
) -> Result<Scene, Refusal> {
    let mut builder = Builder {
        plan,
        hash,
        registrations: PlanTable::new(),
        targets: PlanTable::new(),
        applications: PlanTable::new(),
        read,
        show_hole,
        budget: 65_536,
    };
    let root = plan
        .views
        .get(&view)
        .ok_or(Refusal::Missing)?
        .template
        .map(|template| builder.node(template, rows.first(), 0))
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
    applications: PlanTable<(TemplateId, usize), Rc<PlanTable<InputId, Binding>>>,
    read: &'r mut ReadView<'s>,
    show_hole: &'r mut ShowHole<'s>,
    budget: usize,
}

impl Builder<'_, '_, '_> {
    fn node(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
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
            self.targets.insert(id, targets);
            self.registrations.insert(
                id,
                Registration {
                    plan: self.hash,
                    id,
                    definition: registered,
                    list_windows: Vec::new(),
                    constants,
                },
            );
        }
        let mut node = Node {
            template: id,
            row: row.cloned(),
            holes: PlanTable::new(),
            regions: Vec::new(),
            lists: Vec::new(),
            slots: Vec::new(),
        };
        let targets = &self.targets[&id];
        if let Some(row) = row {
            for (id, hole) in &definition.holes {
                let native = targets.get(id).copied().unwrap_or_default();
                if let Ok(value) = row.field(hole.field)
                    && let Some(value) = (self.show_hole)(node.template, *id, native, value)?
                {
                    node.holes.insert(*id, value);
                }
            }
        }
        self.visit(&definition.root, &mut node, depth)?;
        node.holes.retain(|hole, _| {
            definition.holes[hole].sink == SinkClass::Title || self.targets[&id].contains_key(hole)
        });
        // Keep the typed row for captures and selectors. Text holes display the case name.
        for (id, datum) in node.holes.iter_mut() {
            let hole = &definition.holes[id];
            // A prediction contains ordinary authored strings or references.
            // Only the checked server projection carries a link destination.
            if matches!(hole.sink, SinkClass::InsideLink | SinkClass::OutsideLink) {
                let shown = match &*datum.value {
                    Value::Opaque(bytes) => Value::Text(
                        Text::from_index_key(&bytes.0).map_err(|_| Refusal::InvalidInput)?,
                    ),
                    _ => Value::Undefined,
                };
                *datum = Datum::new(shown, datum.label.clone());
                continue;
            }
            if !matches!(hole.sink, SinkClass::Text | SinkClass::Title) {
                continue;
            }
            let mut ty = hole.ty;
            while let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
                ty = value;
            }
            let mut inner = &*datum.value;
            while let Value::Some(value) = inner {
                inner = &value.value;
            }
            if let (TypeDef::Enum { cases }, Value::Enum(tag)) =
                (&self.plan.types[ty.0 as usize], inner)
            {
                let text = cases.get(tag).ok_or(Refusal::InvalidInput)?;
                *datum = Datum::new(Value::Text(text.clone()), datum.label.clone());
            }
        }
        Ok(node)
    }

    fn visit(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
    ) -> Result<(), Refusal> {
        self.budget = self.budget.checked_sub(1).ok_or(Refusal::Limit)?;
        match template {
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => {
                for child in children {
                    self.visit(child, node, depth)?;
                }
            }
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let arm = node.holes.get(selector).and_then(selector_arm);
                let template = arm.and_then(|arm| arms.get(&arm).copied()).or(*default);
                let child = template
                    .map(|template| self.node(template, node.row.as_ref(), depth + 1))
                    .transpose()?;
                node.regions.push((arm, child));
            }
            TemplateNode::List {
                view, window, item, ..
            } => {
                let rows = (self.read)(*view, Some(window))?;
                let mut list = Vec::with_capacity(rows.len());
                let mut seen = crate::Positions::default();
                for row in &rows {
                    if crate::position(&mut seen, row.id, list.len()) != list.len() {
                        return Err(Refusal::InvalidInput);
                    }
                    list.push((row.id, self.node(*item, Some(row), depth + 1)?));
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
pub use composition::{
    ChildKey, ChildSnapshot, Command, ComposedBatch, Composition, SlotRef, Snapshot,
};

mod diff;
pub(crate) use diff::{Mounted, Renderer};
