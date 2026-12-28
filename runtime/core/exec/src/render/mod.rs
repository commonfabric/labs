//! Declarative render snapshots and incremental change lists.

use std::rc::Rc;

use commonfabric_core_ir::{identity::Id, plan::*};

use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_verify::{copies, hands_out};

use crate::{Datum, Refusal, Value, availability::Outcome, eval::OutputRow};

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
    Root(u32),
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
    /// Shows why the list has no items, or that it has items again.
    ListReason {
        list: ListRef,
        reason: Option<UnavailableReason>,
    },
    Refused {
        event: Option<Vec<u8>>,
    },
    /// The batch paints the new baseline of a view that the page already showed.
    Baseline,
    /// The element of a gesture is gone, or stands for another row or view.
    Outdated,
    /// A handler refused its gesture in the browser with this message.
    Threw {
        text: Text,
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
    /// For each of `lists`, why it could not be computed.
    reasons: Vec<Option<UnavailableReason>>,
    slots: Vec<Slot>,
    /// The label of the value that selected this part of a condition.
    condition: Option<TimedLabel>,
    /// The holes that fill a text field.
    texts: Vec<HoleId>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Scene {
    /// Visit each visible template, including a static root without a row.
    /// Follow a fresh mount's command order. Lists mount from
    /// the end so each item can name its already mounted successor. The last
    /// argument of `visit` holds the labels of what selected the template: the
    /// rows around it, and the selector of each region that it is in.
    pub(crate) fn visit_templates(
        self,
        plan: &ExecutablePlan,
        mut visit: impl FnMut(TemplateId, Option<OutputRow>, &[TimedLabel]),
    ) {
        fn walk(
            node: Node,
            plan: &ExecutablePlan,
            selected_by: &mut Vec<TimedLabel>,
            visit: &mut impl FnMut(TemplateId, Option<OutputRow>, &[TimedLabel]),
        ) {
            let outer = selected_by.len();
            let def = &plan.templates[&node.template];
            // The row has the selectors. A scene keeps only shown holes.
            let label = |selector: &HoleId| {
                let row = node.row.as_ref()?;
                let value = row.field(def.holes[selector].field).ok()?;
                Some(value.label.clone())
            };
            let selectors = regions(&def.root).into_iter().map(|(id, _)| label(&id));
            let selectors: Vec<_> = selectors.collect();
            let row = node.row.as_ref().map(|row| row.record.label.clone());
            visit(node.template, node.row, selected_by);
            selected_by.extend(row);
            for (selector, (_, child)) in selectors.into_iter().zip(node.regions) {
                if let Some(child) = child {
                    let inner = selected_by.len();
                    selected_by.extend(selector);
                    walk(child, plan, selected_by, visit);
                    selected_by.truncate(inner);
                }
            }
            for list in node.lists {
                for (_, child) in list.into_iter().rev() {
                    walk(child, plan, selected_by, visit);
                }
            }
            selected_by.truncate(outer);
        }
        if let Some(root) = self.root {
            walk(root, plan, &mut vec![], &mut visit);
        }
    }
}

/// The selector and the arms of each region of a template, in the order of
/// [`Node::regions`].
pub(crate) fn regions(root: &TemplateNode) -> Vec<(HoleId, &PlanMap<u32, TemplateId>)> {
    fn collect<'a>(node: &'a TemplateNode, out: &mut Vec<(HoleId, &'a PlanMap<u32, TemplateId>)>) {
        match node {
            TemplateNode::Region { selector, arms, .. } => out.push((*selector, arms)),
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
    let mut regions = Vec::new();
    collect(root, &mut regions);
    regions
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
                for (index, (key, _)) in regions(&def.root).iter().enumerate() {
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

type ReadView<'a> =
    dyn FnMut(ViewId, Option<&Window>) -> Result<Outcome<Vec<OutputRow>>, Refusal> + 'a;
type ShowHole<'a> =
    dyn FnMut(TemplateId, HoleId, Target, &Datum) -> Result<Option<Datum>, Refusal> + 'a;
/// Whether everyone may know these labels.
type ShowPlace<'a> = dyn FnMut(&[TimedLabel]) -> bool + 'a;
/// Whether the labels of a value admit it to its place. What the value is, or
/// that it failed, does not count.
type Fits<'a> = dyn FnMut(TemplateId, HoleId, Target, &Datum) -> Result<bool, Refusal> + 'a;

/// What may be drawn.
pub(crate) struct Show<'r, 's> {
    pub hole: &'r mut ShowHole<'s>,
    /// Asked for each template with an element that hands out what it gets. The
    /// region around it stays empty if not everyone may know why it is there,
    /// or if the element may not take a value (CLIENT-62).
    pub place: &'r mut ShowPlace<'s>,
    /// Asked for each value of such a template.
    pub fits: &'r mut Fits<'s>,
}

pub(crate) fn scene<'a>(
    plan: &ExecutablePlan,
    hash: PlanHash,
    view: ViewId,
    rows: &[OutputRow],
    previous: Option<&Mounted>,
    read: &mut ReadView<'a>,
    show: Show<'_, 'a>,
) -> Result<Scene, Refusal> {
    let mut builder = Builder {
        plan,
        hash,
        registrations: PlanTable::new(),
        targets: PlanTable::new(),
        applications: PlanTable::new(),
        read,
        show,
        around: Vec::new(),
        budget: 65_536,
    };
    let root = plan
        .views
        .get(&view)
        .ok_or(Refusal::Missing)?
        .template
        .map(|template| {
            let previous = previous.filter(|m| m.plan == hash);
            let node = builder.node(template, rows.first(), 0, previous)?;
            // Nothing around it can stay empty.
            node.ok_or_else(|| crate::cfc::Cause::PlaceCheck { template }.refused())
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
    applications: PlanTable<(TemplateId, usize), Rc<PlanTable<InputId, Binding>>>,
    read: &'r mut ReadView<'s>,
    show: Show<'r, 's>,
    /// What decided that the template being drawn is there: the labels of the
    /// rows and of the conditions around it.
    around: Vec<TimedLabel>,
    budget: usize,
}

impl Builder<'_, '_, '_> {
    /// Draws a template, or nothing if it has to be left out.
    fn node(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<Option<Node>, Refusal> {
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
        let depths = self.around.len();
        self.around.extend(row.map(|row| row.existence().clone()));
        let shown = if hands_out(&definition.root) {
            (self.show.place)(&self.around) && self.takes(id, row)?
        } else {
            // A button without the text that it copies is of no use.
            !copies(&definition.root) || self.takes(id, row)?
        };
        let drawn = shown.then(|| self.draw(id, row, depth, previous));
        self.around.truncate(depths);
        Ok(drawn.transpose()?.flatten())
    }

    /// Whether the labels let each value of this template go where it is shown.
    fn takes(&mut self, id: TemplateId, row: Option<&OutputRow>) -> Result<bool, Refusal> {
        let Some(row) = row else { return Ok(true) };
        for (key, hole) in &self.plan.templates[&id].holes {
            let target = self.targets[&id].get(key).copied().unwrap_or_default();
            let Ok(value) = row.field(hole.field) else {
                continue;
            };
            if !(self.show.fits)(id, *key, target, value)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn draw(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<Option<Node>, Refusal> {
        let definition = &self.plan.templates[&id];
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
            reasons: Vec::new(),
            slots: Vec::new(),
            condition: None,
            texts: Vec::new(),
        };
        let targets = &self.targets[&id];
        let texts = targets.iter().filter(|(_, target)| target.entered);
        node.texts.extend(texts.map(|(&hole, _)| hole));
        if let Some(row) = row {
            for (key, hole) in &definition.holes {
                let target = targets.get(key).copied().unwrap_or_default();
                let checked = match row.field(hole.field) {
                    // A position without a value shows nothing (LANG-92).
                    Ok(value) if value.reason().is_none() => {
                        (self.show.hole)(id, *key, target, value)?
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
            return Ok(Some(node));
        }
        let start = self.budget;
        if !self.visit(&definition.root, &mut node, depth, previous)? {
            return Ok(None);
        }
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
        Ok(Some(node))
    }

    /// Draws what is in a template. Returns `false` if a part without a region of
    /// its own has to be left out, as in a plan from before: then the nearest
    /// region around it stays empty.
    fn visit(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<bool, Refusal> {
        self.budget = self.budget.checked_sub(1).ok_or(Refusal::Limit)?;
        match template {
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => {
                for child in children {
                    if !self.visit(child, node, depth, previous)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => self.part(template, node, depth, previous),
        }
    }

    /// Draws a part of a template that is not an element around others. Elements
    /// nest deeply, and each of them would keep room on the stack for the values
    /// that are only used here if this was in [`Self::visit`]. Returns what
    /// [`Self::visit`] returns.
    #[inline(never)]
    fn part(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<bool, Refusal> {
        match template {
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let value = node.holes.get(selector);
                let arm = value.and_then(selector_arm);
                let field = self.plan.templates[&node.template].holes[selector].field;
                let row = node.row.as_ref();
                let condition = row.and_then(|row| row.field(field).ok());
                let unavailable = condition.is_some_and(|v| v.reason().is_some());
                let template = value
                    .map_or(*default, |value| selected(value, arms, *default))
                    .filter(|_| !unavailable);
                let condition = condition.map(|value| value.label.clone());
                let depths = self.around.len();
                self.around.extend(value.map(|value| value.label.clone()));
                let child = template
                    .map(|template| self.node(template, row, depth + 1, None))
                    .transpose()?;
                self.around.truncate(depths);
                // The page shows the default for a selector that has no arm.
                match child {
                    Some(None) if default.is_some() => return Ok(false),
                    Some(None) => node.regions.push((None, None)),
                    child => {
                        let mut child = child.flatten();
                        if let Some(child) = &mut child {
                            child.condition = condition;
                        }
                        node.regions.push((arm, child));
                    }
                }
            }
            TemplateNode::List {
                view, window, item, ..
            } => {
                let (rows, reason) = match (self.read)(*view, Some(window))? {
                    Ok(rows) => (rows, None),
                    Err(failure) => (Vec::new(), Some((&failure.reason).into())),
                };
                let mut list = Vec::with_capacity(rows.len());
                let mut seen = crate::Positions::default();
                let old = previous.and_then(|m| m.lists.get(node.lists.len()));
                let mut positions = None;
                for row in &rows {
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
                    let Some(drawn) = self.node(*item, Some(row), depth + 1, prior)? else {
                        return Ok(false);
                    };
                    list.push((row.id, drawn));
                }
                node.lists.push(list);
                node.reasons.push(reason);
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
                    // The slot of an instance that the page opens itself is
                    // empty here (CLIENT-41).
                    Some(Value::Undefined | Value::Opaque(_)) | None => None,
                    _ => return Err(Refusal::InvalidInput),
                };
                node.slots.push(Slot::Member(*interface, *view, target));
            }
            _ => {}
        }
        Ok(true)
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
pub(crate) use targets::{Target, bound_text, hole_targets, text_payloads};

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
pub fn event_binding<'a>(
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
pub use composition::{
    ChildKey, ChildSnapshot, Command, ComposedBatch, Composition, SlotRef, Snapshot,
};
pub(crate) use composition::{MountedRoot, UNAVAILABLE, replaced};

mod diff;
pub(crate) use diff::{Given, Mounted, Renderer, Typed, text_hash};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{browser_fixture as fixture, runtime::QueryOrder};
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_static_root_is_visible_without_an_output_row() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        root.holes.clear();
        root.root = TemplateNode::Fragment { children: vec![] };
        let shown = scene(
            &plan,
            executable_hash(&plan).unwrap(),
            fixture::VIEW,
            &[],
            None,
            &mut |_, _| unreachable!(),
            Show {
                hole: &mut |_, _, _, _| unreachable!(),
                place: &mut |_| unreachable!(),
                fits: &mut |_, _, _, _| unreachable!(),
            },
        )
        .unwrap();
        let mut visible = Vec::new();
        shown.visit_templates(&plan, |id, row, _| visible.push((id, row.is_some())));
        assert_eq!(visible, [(TemplateId(0), false)]);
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
            existence: None,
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
                &mut |_, _| Ok(Ok(rows.clone())),
                Show {
                    hole: &mut |_, _, _, v| Ok(allowed.then(|| v.clone())),
                    place: &mut |_| true,
                    fits: &mut |_, _, _, _| Ok(true),
                },
            )
            .unwrap();
            let mut batch = RenderBatch::default();
            let root = renderer
                .render(1, previous, scene, &mut batch)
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

    /// A page with a map in the first arm of a condition, with or without a default,
    /// and its only row, which is there for a reason with the label `existence`.
    fn page_with_a_map(
        default: Option<TemplateId>,
        [existence, public]: [TimedLabel; 2],
    ) -> (ExecutablePlan, OutputRow) {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        let selector = *root.holes.keys().next().unwrap();
        root.root = TemplateNode::Region {
            selector,
            arms: [(1, MAP)].into(),
            default,
        };
        let map = TemplateNode::Component {
            component: "cf-map".into(),
            properties: Default::default(),
            events: Default::default(),
            children: vec![],
        };
        let mut arm = root.clone();
        arm.holes.clear();
        for (id, node) in [
            (MAP, map),
            (OTHER, TemplateNode::Fragment { children: vec![] }),
        ] {
            arm.root = node;
            plan.templates.insert(id, arm.clone());
        }
        let key = Datum::new(Value::Int(1), public.clone());
        let row = OutputRow {
            existence: Some(existence),
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Record([(fixture::KEY.0, key)].into()), public),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        (plan, row)
    }
    const MAP: TemplateId = TemplateId(1);
    const OTHER: TemplateId = TemplateId(2);

    /// The page asks for the reason why the row is there too. A default stands for a
    /// value that no arm names. It says nothing about a map that is left out, so it
    /// does not take its place.
    #[test]
    fn a_map_is_left_out_for_the_reason_of_its_row_and_no_default_stands_for_it() {
        let mut labels = LabelDictionary::default();
        let public = labels.public();
        let private = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Label::default()
        };
        let private = labels.intern(private).unwrap();
        for default in [None, Some(OTHER)] {
            for existence in [&public, &private] {
                let (plan, row) = page_with_a_map(default, [existence.clone(), public.clone()]);
                let scene = scene(
                    &plan,
                    executable_hash(&plan).unwrap(),
                    fixture::VIEW,
                    &[row],
                    None,
                    &mut |_, _| Err(Refusal::Missing),
                    Show {
                        hole: &mut |_, _, _, value| Ok(Some(value.clone())),
                        place: &mut |around| around.iter().all(|label| *label == public),
                        fits: &mut |_, _, _, _| Ok(true),
                    },
                );
                let there = *existence == public;
                if there || default.is_none() {
                    let root = scene.unwrap().root.unwrap();
                    let shown = root.regions[0].1.as_ref().map(|node| node.template);
                    assert_eq!(shown, there.then_some(MAP));
                } else {
                    assert!(scene.is_err());
                }
            }
        }
    }

    /// A plan holds at most 64 values inside each other, and a page at most 32
    /// templates. A page with elements nearly that deep in each of its templates
    /// fits on the stack of a browser, which is 1 MiB.
    #[test]
    fn the_deepest_page_fits_on_the_stack() {
        const TEMPLATES: u32 = 32;
        const ELEMENTS: usize = 56;
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let page = plan.templates[&TemplateId(0)].clone();
        let selector = *page.holes.keys().next().unwrap();
        for id in 0..TEMPLATES {
            let next = (id + 1 < TEMPLATES).then_some((1, TemplateId(id + 1)));
            let mut template = page.clone();
            template.root = TemplateNode::Region {
                selector,
                arms: next.into_iter().collect(),
                default: None,
            };
            for _ in 0..ELEMENTS {
                template.root = TemplateNode::Element {
                    tag: "div".into(),
                    attributes: Default::default(),
                    children: vec![template.root],
                    events: Default::default(),
                };
            }
            plan.templates.insert(TemplateId(id), template);
        }
        let public = LabelDictionary::default().public();
        let key = Datum::new(Value::Int(1), public.clone());
        let row = OutputRow {
            existence: None,
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Record([(fixture::KEY.0, key)].into()), public),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        let scene = scene(
            &plan,
            executable_hash(&plan).unwrap(),
            fixture::VIEW,
            &[row],
            None,
            &mut |_, _| Err(Refusal::Missing),
            Show {
                hole: &mut |_, _, _, value| Ok(Some(value.clone())),
                place: &mut |_| true,
                fits: &mut |_, _, _, _| Ok(true),
            },
        );
        let scene = scene.unwrap();
        let mut at = scene.root.as_ref();
        let mut templates = 0;
        while let Some(node) = at {
            at = node.regions[0].1.as_ref();
            templates += 1;
        }
        assert_eq!(templates, TEMPLATES);
    }
}
