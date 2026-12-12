//! Declarative render snapshots and incremental change lists.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{identity::Id, plan::*};

use crate::{Datum, Refusal, Value, eval::OutputRow};

/// A mounted instance or the implicit instance of an active region.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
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
    pub definition: TemplateDef,
    pub constants: BTreeMap<ConstantId, Literal>,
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
#[derive(Clone)]
pub(crate) struct Scene {
    pub plan: PlanHash,
    pub root: Option<Node>,
    pub registrations: BTreeMap<TemplateId, Registration>,
}

#[derive(Clone)]
pub(crate) struct Node {
    template: TemplateId,
    row: Option<OutputRow>,
    holes: PlanTable<HoleId, Datum>,
    regions: Vec<(Option<u32>, Option<Node>)>,
    lists: Vec<Vec<(Id, Node)>>,
}

impl Scene {
    /// Combines one prediction with its preceding visible snapshot before diffing.
    pub(crate) fn predict(&mut self, next: &Self, template: TemplateId, holes: &PlanKeys<HoleId>) {
        fn visit(
            current: &mut Node,
            next: &Node,
            template: TemplateId,
            holes: &PlanKeys<HoleId>,
            definitions: &BTreeMap<TemplateId, Registration>,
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
                        current.regions[index] = next.regions[index].clone();
                    }
                }
            }
            for ((_, old), (_, new)) in current.regions.iter_mut().zip(&next.regions) {
                if let (Some(old), Some(new)) = (old, new) {
                    visit(old, new, template, holes, definitions)
                }
            }
            for (list, new) in current.lists.iter_mut().zip(&next.lists) {
                for (id, child) in list {
                    if let Some((_, node)) = new.iter().find(|(key, _)| key == id) {
                        visit(child, node, template, holes, definitions)
                    }
                }
            }
        }
        if let (Some(current), Some(new)) = (&mut self.root, &next.root) {
            visit(current, new, template, holes, &next.registrations);
            self.registrations.extend(next.registrations.clone());
        }
    }
}

type ReadView<'a> = dyn FnMut(ViewId, Option<&Window>) -> Result<Vec<OutputRow>, Refusal> + 'a;
type ShowHole<'a> = dyn FnMut(&Hole, Target, &Datum) -> Result<Option<Datum>, Refusal> + 'a;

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
        registrations: BTreeMap::new(),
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
    registrations: BTreeMap<TemplateId, Registration>,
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
        if let std::collections::btree_map::Entry::Vacant(entry) = self.registrations.entry(id) {
            let mut constants = BTreeMap::new();
            collect_constants(self.plan, &definition.root, &mut constants);
            entry.insert(Registration {
                plan: self.hash,
                id,
                definition: definition.clone(),
                constants,
            });
        }
        let mut node = Node {
            template: id,
            row: row.cloned(),
            holes: PlanTable::new(),
            regions: Vec::new(),
            lists: Vec::new(),
        };
        let targets = hole_targets(&definition.root);
        if let Some(row) = row {
            for (id, hole) in &definition.holes {
                let native = targets.get(id).copied().unwrap_or_default();
                if let Ok(value) = row.field(hole.field)
                    && let Some(value) = (self.show_hole)(hole, native, value)?
                {
                    node.holes.insert(*id, value);
                }
            }
        }
        self.visit(&definition.root, &mut node, depth)?;
        node.holes.retain(|id, _| targets.contains_key(id));
        // Keep the typed row for captures and selectors. Text holes display the case name.
        for (id, datum) in node.holes.iter_mut() {
            let hole = &definition.holes[id];
            if hole.sink != SinkClass::Text {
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
                let mut seen = BTreeSet::new();
                for row in &rows {
                    if !seen.insert(row.id) {
                        return Err(Refusal::InvalidInput);
                    }
                    list.push((row.id, self.node(*item, Some(row), depth + 1)?));
                }
                node.lists.push(list);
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

/// A local editor displays its text to the authenticated viewer.
#[derive(Default, Clone, Copy)]
pub(crate) struct Target {
    pub native: bool,
    editor: bool,
}

impl Target {
    pub fn sink<'a>(
        self,
        hole: &'a Hole,
        datum: &Datum,
        plan: &ExecutablePlan,
        world: &crate::World,
    ) -> &'a SinkClass {
        let mut datum = datum;
        while let Value::Some(child) = &*datum.value {
            datum = child;
        }
        if self.editor
            && matches!(*datum.value, Value::Text(_))
            && world.field_labels.iter().any(|((relation, _), label)| {
                *label == datum.label && plan.relations[relation].scope == Scope::PerSession
            })
            && matches!(&hole.sink,SinkClass::ComponentProperty{property} if property.index_key()==b"value")
        {
            &SinkClass::Text
        } else {
            &hole.sink
        }
    }
}
/// Intersects destination permissions over all uses of a hole.
pub(crate) fn hole_targets(node: &TemplateNode) -> BTreeMap<HoleId, Target> {
    let mut targets = BTreeMap::new();
    target_holes(node, &mut targets);
    targets
}

fn target_holes(node: &TemplateNode, targets: &mut BTreeMap<HoleId, Target>) {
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
        TemplateNode::Hole { hole } => {
            targets.entry(*hole).or_default().editor = false;
            return;
        }
        _ => return,
    };
    if let Some(attributes) = attributes {
        let native = node.uses_native_properties();
        for (name, attribute) in attributes.iter() {
            if let Attribute::Hole { hole } = attribute {
                let editor = matches!(node,TemplateNode::Component{component,..} if component.index_key()==b"cf-input" && name.index_key()==b"value");
                targets
                    .entry(*hole)
                    .and_modify(|target| {
                        target.native |= native;
                        target.editor &= editor;
                    })
                    .or_insert(Target { native, editor });
            }
        }
    }
    for child in children {
        target_holes(child, targets);
    }
}

fn collect_constants(
    plan: &ExecutablePlan,
    node: &TemplateNode,
    values: &mut BTreeMap<ConstantId, Literal>,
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
        TemplateNode::Fragment { children } => children,
        _ => return None,
    };
    children
        .iter()
        .find_map(|child| event_binding(child, index))
}

mod diff;
pub(crate) use diff::{Mounted, Renderer};
